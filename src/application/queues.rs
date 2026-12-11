//! Application queue authority. Every SQL step yields through the existing
//! collection mailbox; audio retirement and SQL publication are separate fences.
use super::*;
use crate::collections::{
    CollectionId, CollectionMember, CollectionName, CollectionStamp, CollectionState, QueueCursor,
    QueueId, SnapshotDestination,
};
use crate::playback::device::{
    DesiredState, ProcessingCapture, RetirementStamp, TargetProcessing, TargetRequest,
    TargetRetirement, TargetStamp, TargetStatus, TransitionReason,
};
use crate::worker::collections::{self as w, DraftToken, PinToken, Request as R, Response as S};
use std::io::{Read, Write};
use std::time::Instant;

const JOURNAL_LIMIT: usize = 256 * 1024;
fn repeat_code(mode: settings::RepeatMode) -> u8 {
    match mode {
        settings::RepeatMode::Off => 0,
        settings::RepeatMode::Queue => 1,
        settings::RepeatMode::One => 2,
    }
}
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RecoveryRecord {
    schema: u8,
    receipt: Vec<u8>,
    operation: u64,
    action: u64,
}
impl RecoveryRecord {
    fn receipt(&self, paths: &AppPaths) -> io::Result<crate::collections::MembershipDraft> {
        if self.schema != 1 || self.operation == 0 || self.action == 0 || self.receipt.len() > 32786
        {
            return Err(io::Error::other("Queue recovery record is invalid"));
        }
        crate::collections::MembershipDraft::decode_recovery(&self.receipt, paths)
            .map_err(io::Error::other)
    }
}

/// Bounded commands for queue UI and the separately owned bulk preparer.
#[derive(Debug)]
pub enum QueueCommand {
    #[doc(hidden)]
    PreparationStarted(PreparedDestination),
    #[doc(hidden)]
    PreparationRetired(PreparationIntent),
    Select(QueueId),
    Delete(CollectionStamp),
    Create(CollectionName),
    Rename {
        stamp: CollectionStamp,
        name: CollectionName,
    },
    Append {
        stamp: CollectionStamp,
        track: TrackId,
    },
    /// Transfer the same worker's sealed ReplaceTemporary receipt. This owner
    /// publishes once and retires the receipt even if a later command supersedes it.
    PreparedTemporary {
        intent: PreparationIntent,
        token: DraftToken,
    },
    PreparedAction {
        intent: PreparationIntent,
        prepared: w::actions::PreparedAction,
    },
    PlayRow(TrackId),
    /// Explicit zero-start of one captured member of the selected Queue.
    /// Unlike PlayRow this never creates or replaces Temporary Queue.
    PlayMember {
        stamp: CollectionStamp,
        member: CollectionMember,
    },
    Preferences {
        expected_revision: u64,
        draft: settings::PlaybackPreferences,
    },
    ReadbackPreferences {
        request_id: u64,
    },
    Refresh,
}
/// Frozen before capture/build. Append never grants Play authority.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreparedDestination {
    Temporary,
    Append(CollectionStamp),
    /// Prepared creation is always inactive and never grants Play authority.
    CreateQueue,
    CreatePlaylist,
}
/// Affine handoff returned at the original user action, before asynchronous SQL.
/// Private fields prevent completion-time construction or retargeting.
#[derive(Debug)]
pub struct PreparationIntent {
    ticket: QueueTicket,
    action: u64,
    destination: PreparedDestination,
    owner: std::sync::Weak<Shared>,
}
/// Failed completion retains its bounded command/affine intent for retry.
/// Boxing occurs only on rejection, keeping the normal scalar result small.
pub type PreparationAdmissionError = (CommandAdmission, Box<QueueCommand>);
#[path = "queue_boundary.rs"]
mod boundary_runtime;
pub(super) struct QueueBoundaryRegistration {
    pub action: u64,
    pub generation: u64,
    pub expected: crate::playback::typed_transport::boundary::Snapshot,
    pub session: Arc<crate::playback::typed_transport::boundary::Session>,
    pub policy: Arc<crate::playback::typed_transport::boundary::Policy>,
    pub policy_word: crate::playback::typed_transport::boundary::PolicyWord,
    pub identity: crate::pcm::Identity,
    pub track: TrackId,
    pub facts: crate::metadata::technical::Facts,
    pub proof: crate::worker::playback_authority::BoundaryProof,
}
impl PreparationIntent {
    pub(super) fn belongs_to(&self, owner: &Arc<Shared>) -> bool {
        std::sync::Weak::ptr_eq(&self.owner, &Arc::downgrade(owner))
    }
    pub(super) fn transport_action(&self) -> u64 {
        self.action
    }
    pub fn ticket(&self) -> QueueTicket {
        self.ticket
    }
    pub fn destination(&self) -> PreparedDestination {
        self.destination
    }
}
impl QueueCommand {
    pub(super) fn ordinary_admission(&self) -> bool {
        !matches!(
            self,
            Self::PreparationStarted(_)
                | Self::PreparationRetired(_)
                | Self::PreparedTemporary { .. }
                | Self::PreparedAction { .. }
        )
    }
    pub(super) fn fences_playback(&self) -> bool {
        matches!(
            self,
            Self::Select(_) | Self::PlayRow(_) | Self::PlayMember { .. }
        )
    }
    fn prepared_intent(&self) -> Option<&PreparationIntent> {
        match self {
            Self::PreparedTemporary { intent, .. } | Self::PreparedAction { intent, .. } => {
                Some(intent)
            }
            Self::PreparationRetired(intent) => Some(intent),
            _ => None,
        }
    }
    fn prepared_creation(&self) -> bool {
        self.prepared_intent().is_some_and(|i| {
            matches!(
                i.destination,
                PreparedDestination::CreateQueue | PreparedDestination::CreatePlaylist
            )
        })
    }
    fn prepared_append(&self) -> Option<CollectionStamp> {
        match self.prepared_intent()?.destination {
            PreparedDestination::Append(stamp) => Some(stamp),
            _ => None,
        }
    }
}
#[derive(Clone, Debug)]
pub struct QueueRow {
    pub stamp: CollectionStamp,
    pub name: Arc<str>,
    pub temporary: bool,
    pub count: Option<u64>,
    pub last_play_sequence: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PositionProvenance {
    Consumed,
    Validated,
    Requested,
    Stop,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueueTicket(pub u64);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueueOutcome {
    Completed,
    Superseded,
    Failed,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueueAcknowledgment {
    pub ticket: QueueTicket,
    pub operation: u64,
    pub outcome: QueueOutcome,
}
/// Original Application lifetime/ticket/outcome receipt. Clones share one
/// consumption flag; no public constructor can manufacture terminal evidence.
#[derive(Clone)]
pub struct QueuePreparationTerminalReceipt(Arc<PreparationTerminalInner>);
struct PreparationTerminalInner {
    owner: std::sync::Weak<Shared>,
    ticket: QueueTicket,
    outcome: crate::collections::SnapshotOutcome,
    requested: std::sync::atomic::AtomicBool,
    consumed: std::sync::atomic::AtomicBool,
}
impl std::fmt::Debug for QueuePreparationTerminalReceipt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QueuePreparationTerminalReceipt")
            .field("ticket", &self.ticket())
            .field("outcome", &self.outcome())
            .finish_non_exhaustive()
    }
}
impl QueuePreparationTerminalReceipt {
    pub fn ticket(&self) -> QueueTicket {
        self.0.ticket
    }
    pub fn outcome(&self) -> crate::collections::SnapshotOutcome {
        self.0.outcome
    }
    fn consumed(&self) -> bool {
        self.0.consumed.load(Ordering::Acquire)
    }
}
/// A previously consumed row retained for display during a same-Queue transition.
/// This is never a target, cursor, readiness fact or action credential.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConsumedQueueDisplay {
    pub stamp: CollectionStamp,
    pub member: CollectionMember,
}
#[derive(Clone, Debug, Default)]
pub struct QueuePresentation {
    /// Original exceptional receipt projection; its constructor/consumption
    /// authority stays private to this Application owner.
    pub terminal_receipt: Option<QueuePreparationTerminalReceipt>,
    /// Last shared catalog currency actually observed by the original SQL owner.
    /// This invalidates frontend projections; it never grants capture authority.
    pub catalog_revision: Option<u64>,
    /// At most 17 rows / 8704 UTF-8 name bytes, independent of worker payloads.
    /// Snapshots share immutable catalog storage; count publication uses COW.
    pub rows: Arc<[QueueRow]>,
    pub selected: Option<QueueId>,
    /// Actual consumed membership only; never the prepared/selected target.
    pub current: Option<CollectionMember>,
    pub retained_current: Option<ConsumedQueueDisplay>,
    pub target: Option<TrackId>,
    pub position_provenance: Option<PositionProvenance>,
    pub last_retirement: Option<TargetRetirement>,
    pub busy: bool,
    /// Compatibility-named availability fact for ordinary cursor persistence
    /// and an authenticated same-Queue handoff. Never action/source authority.
    pub checkpoint_allows_play: bool,
    pub operation: u64,
    pub completed: u64,
    pub acknowledgment: Option<QueueAcknowledgment>,
    pub preferences: settings::PlaybackPreferences,
    pub preference_request: u64,
    pub preference_pending: bool,
    /// Exact unresolved original write eligible for explicit readback only.
    /// Pending readback retains this identity; replacement is never retried.
    pub preference_readback_request: Option<u64>,
    pub persistence_error: Option<Arc<str>>,
    /// A failed transferred preparation still owns its intent/receipt. No
    /// automatic retry is allowed; close must report this retained disposition.
    pub preparation_cleanup_error: Option<Arc<str>>,
    pub restored: bool,
}

impl QueuePresentation {
    /// Full membership currency still belongs to the QueueDisplay's bind stamp.
    pub fn display_current(&self) -> Option<CollectionMember> {
        self.current.or_else(|| {
            self.retained_current
                .filter(|old| {
                    matches!(old.stamp.id, CollectionId::Queue(id) if Some(id) == self.selected)
                        && self.rows.iter().any(|row| row.stamp == old.stamp)
                })
                .map(|old| old.member)
        })
    }
    fn acknowledge(&mut self, acknowledgment: QueueAcknowledgment) {
        if self
            .acknowledgment
            .is_none_or(|prior| prior.ticket.0 <= acknowledgment.ticket.0)
        {
            self.acknowledgment = Some(acknowledgment);
        }
    }
}

#[derive(Debug)]
enum Intent {
    Command(QueueCommand),
    Launch,
    Skip(Navigation),
    Reconcile,
    Verify,
    Resume,
    ApplySettings(SettingsRestart),
    Seek,
    Automatic(CollectionMember),
    Checkpoint,
    Successor,
    Boundary,
    TerminalFallback {
        stamp: CollectionStamp,
        predecessor: CollectionMember,
        mode: settings::RepeatMode,
    },
    Recover(crate::collections::MembershipDraft),
}
fn terminal_resolution(job: &mut Job) -> Option<Phase> {
    let Intent::TerminalFallback {
        predecessor, mode, ..
    } = job.intent
    else {
        return None;
    };
    job.cursor = None;
    if job.member.is_some() && !job.terminal_probe {
        return Some(Phase::Pin);
    }
    job.after = Some(predecessor.ordinal);
    job.repeat_mode = mode; // Frozen by actual renderer terminal cut, not a new read.
    if mode == settings::RepeatMode::One {
        job.member = Some(predecessor);
        Some(Phase::Pin)
    } else {
        Some(Phase::Neighbor)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Idle,
    State,
    Catalog,
    CatalogCount,
    CatalogScan,
    Inspect,
    CleanBegin,
    Begin,
    Prepare,
    Seal,
    Retire,
    Release,
    CommitState,
    Commit,
    Persist,
    Recover,
    Outcome,
    RetireDraft,
    Reload,
    Destination,
    Cursor,
    ValidateCursor,
    VerifyIdentity,
    VerifySource,
    RefreshIdentity,
    RefreshMember,
    Ordinal,
    Pin,
    Neighbor,
    Source,
    Admit,
    Target,
    BoundaryState,
    BoundarySummary,
    BoundaryRegister,
    Playing,
    Checkpoint,
    Done,
}
#[derive(Clone, Copy)]
enum PreparedDraft {
    Primitive(DraftToken),
    Action(w::actions::ActionToken),
}
struct Job {
    operation: u64,
    action: u64,
    ticket: QueueTicket,
    intent: Intent,
    repeat_mode: settings::RepeatMode,
    desired: DesiredState,
    reason: TransitionReason,
    settings_apply: Option<SettingsRestart>,
    destination: Option<CollectionStamp>,
    member: Option<CollectionMember>,
    cursor: Option<QueueCursor>,
    old: Option<QueueCursor>,
    draft: Option<PreparedDraft>,
    retirement: Option<RetirementStamp>,
    after: Option<u64>,
    wrapped: bool,
    catalog_only: bool,
    cancelled: bool,
    publication_error: Option<Arc<str>>,
    external: bool,
    preparation: bool,
    failed: bool,
    committed: bool,
    inactive: bool,
    reconcile: bool,
    reset_position: bool,
    restart_exhausted: bool,
    refreshed_read: bool,
    rejected_switch: bool,
    switch_stop: bool,
    read_recovery: Option<(Phase, CollectionStamp, TrackId)>,
    presentation_refresh: bool,
    presentation_scan: Option<w::ScanToken>,
    presentation_next: Phase,
    verification: Option<LiveVerification>,
    terminal_candidate: Option<crate::collections::SnapshotOutcome>,
    continuation_capture: Option<boundary_runtime::ContinuationCapture>,
    // Resolve a safely ended boundary before positional retirement. A genuine
    // no-next result must leave its consumed source/cursor intact.
    terminal_probe: bool,
    checkpoint_observation: Option<CheckpointObservation>,
    checkpoint_requested_during_job: bool,
}
impl Job {
    fn checkpoint_resets_position(&self) -> bool {
        self.rejected_switch && self.switch_stop || self.reset_position
    }
    fn continue_with_active_settings(&mut self) {
        self.settings_apply = None;
        self.intent = Intent::Reconcile;
        self.reason = TransitionReason::QueueRestore;
    }
}
/// Acknowledged timed-checkpoint identity, not a cursor or playback credential.
/// No source bytes are retained. Other checkpoint paths invalidate this memo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CheckpointObservation {
    stamp: CollectionStamp,
    track: TrackId,
    generation: u64,
    source_session: u64,
    frame: u64,
}
#[derive(Clone, Copy)]
struct LiveVerification {
    active: CollectionStamp,
    target: Option<TargetStamp>,
    generation: u64,
    source_session: u64,
    track: TrackId,
}
pub(super) const TUPLE_RESTART_INLINE_BYTES: usize = boundary_runtime::TUPLE_RESTART_INLINE_BYTES;
pub(super) struct Runtime {
    boundary: boundary_runtime::Runtime,
    repeat_policy: Option<Arc<crate::playback::typed_transport::boundary::Policy>>,
    phase: Phase,
    waiting: Option<(u64, Phase)>,
    job: Option<Job>,
    commands: VecDeque<(u64, QueueTicket, Intent)>,
    state: Option<CollectionState>,
    active: Option<CollectionStamp>,
    pin: Option<PinToken>,
    target: Option<TargetStamp>,
    candidate: Option<CollectionMember>,
    current: Option<CollectionMember>,
    retained_display: Option<(u64, u64, ConsumedQueueDisplay)>,
    successor: Option<CollectionMember>,
    successor_repeat_mode: Option<settings::RepeatMode>,
    terminal_boundary_used: Option<u64>,
    sequence: u64,
    initialized: bool,
    // Explicit Stop before the first restored target differs from silent
    // startup. Retain it across a later Pause/Play until that target is admitted.
    launch_reset_position: bool,
    recorded: Option<(QueueId, u64)>,
    checkpoint_at: Instant,
    prepared: Option<Prepared>,
    halted: bool,
    shutting_down: bool,
    close_rebased: bool,
    checkpoint_due: bool,
    checkpoint_observation: Option<CheckpointObservation>,
    effective: DesiredState,
    journal: Option<Vec<u8>>,
    preference_action: Option<u64>,
    control_action: Option<(u64, DesiredState)>,
    preparing: Option<QueueTicket>,
    completion: Option<(u64, QueueTicket, Intent)>,
    preparation_failure_ack: Option<QueueTicket>,
    library_dirty: bool,
    catalog_dirty: bool,
}
impl Default for Runtime {
    fn default() -> Self {
        Self {
            boundary: Default::default(),
            repeat_policy: None,
            phase: Phase::Idle,
            waiting: None,
            job: None,
            // Admission is capped by length, independently of retained capacity.
            // Allocate on the first queued intent, then reuse that backing.
            commands: VecDeque::new(),
            state: None,
            active: None,
            pin: None,
            target: None,
            candidate: None,
            current: None,
            retained_display: None,
            successor: None,
            successor_repeat_mode: None,
            terminal_boundary_used: None,
            sequence: 0,
            initialized: false,
            launch_reset_position: false,
            recorded: None,
            checkpoint_at: Instant::now(),
            prepared: None,
            halted: false,
            shutting_down: false,
            close_rebased: false,
            checkpoint_due: false,
            checkpoint_observation: None,
            effective: DesiredState::Stopped,
            journal: None,
            preference_action: None,
            control_action: None,
            preparing: None,
            completion: None,
            preparation_failure_ack: None,
            library_dirty: false,
            catalog_dirty: false,
        }
    }
}
impl Owner {
    fn retire_queue_display(&mut self) {
        self.queues.retained_display = None;
        self.view.queues.retained_current = None;
    }
    /// Called only by an accepted same-membership transition. This carries the
    /// last consumed display into the new action; it does not reauthorize its
    /// old action or promote an intermediate prepared target to consumed current.
    pub(super) fn capture_queue_display(&self) -> Option<(u64, u64, ConsumedQueueDisplay)> {
        let stamp = self.queues.active?;
        if self.action != self.shared.latest_action.load(Ordering::Acquire)
            || self.shared.closing.load(Ordering::Acquire)
            || self.view.state != ApplicationState::Ready
            || self.view.library_failure.is_some()
            || self.view.sources.removing
            || self.queues.halted
            || self.queues.shutting_down
            || stamp.library_revision != self.library.database_generation()
            || !matches!(stamp.id, CollectionId::Queue(id) if self.view.queues.selected == Some(id))
            || !self.view.queues.rows.iter().any(|row| row.stamp == stamp)
            || self
                .view
                .playback
                .as_ref()
                .is_some_and(|p| p.failure.is_some() || p.teardown_failure.is_some())
        {
            return None;
        }
        self.queues
            .current
            .filter(|member| {
                self.selected_source
                    .as_ref()
                    .is_some_and(|source| source.0.anchor.id() == member.track)
            })
            .and_then(|member| {
                self.view.playback.as_ref().map(|p| {
                    (
                        self.action,
                        p.generation,
                        ConsumedQueueDisplay { stamp, member },
                    )
                })
            })
            .or_else(|| {
                self.queues
                    .retained_display
                    .filter(|(_, _, display)| display.stamp == stamp)
                    .map(|(_, generation, display)| (self.action, generation, display))
            })
    }
    pub(super) fn retain_queue_display_for_action(&mut self) {
        self.queues.retained_display = self.capture_queue_display();
    }
    pub(super) fn queue_retained_display(&self) -> Option<ConsumedQueueDisplay> {
        let (action, _, display) = self.queues.retained_display?;
        (action == self.shared.latest_action.load(Ordering::Acquire)
            && !self.shared.closing.load(Ordering::Acquire)
            && self.view.state == ApplicationState::Ready
            && self.view.library_failure.is_none()
            && !self.view.sources.removing
            && !self.queues.halted
            && !self.queues.shutting_down
            && display.stamp.library_revision == self.library.database_generation()
            && self.queues.active == Some(display.stamp)
            && matches!(display.stamp.id, CollectionId::Queue(id) if self.view.queues.selected == Some(id))
            && self.view.queues.rows.iter().any(|row| row.stamp == display.stamp))
        .then_some(display)
    }
    pub(super) fn reconcile_queue_display(&mut self) {
        // Publish the latest actual consumed observation with its display fact.
        // Retention never writes runtime current or cursor provenance.
        self.view.queues.current = self.queues.current;
        let display = self.queue_retained_display();
        if display.is_none() {
            self.queues.retained_display = None;
        }
        self.view.queues.retained_current = display;
    }
    /// Rich capture for the parent's original action-registration adapter. SQL
    /// validates this proof through its reserved original mailbox; registration
    /// and activation must still compare action/task/gate before exposing B.
    pub(super) fn queue_boundary_registration(
        &mut self,
        selected: CollectionState,
        candidate: Option<&LibrarySource>,
    ) -> io::Result<QueueBoundaryRegistration> {
        use crate::playback::typed_transport::boundary;
        let player = self
            .playback
            .as_ref()
            .ok_or_else(|| io::Error::other("No original playback owner"))?;
        let source = self
            .selected_source
            .as_ref()
            .ok_or_else(|| io::Error::other("No original selected source"))?;
        let (session, identity, expected) = player
            .capture_boundary_predecessor(&source.0)
            .ok_or_else(|| {
                io::Error::other("Original current source is not ready or projection changed")
            })?;
        let snapshot = player.snapshot();
        let action = self.action;
        let target = self
            .queues
            .target
            .ok_or_else(|| io::Error::other("No original Queue target"))?;
        let stamp = self
            .queues
            .active
            .ok_or_else(|| io::Error::other("No original Queue stamp"))?;
        let predecessor = self
            .queues
            .current
            .or(self.queues.candidate)
            .ok_or_else(|| io::Error::other("No original Queue predecessor"))?;
        if action != self.shared.latest_action.load(Ordering::Acquire)
            || self.shared.closing.load(Ordering::Acquire)
            || self.playback_intent != PlaybackIntent::Playing
            || snapshot.generation != target.generation
            || snapshot.source_session != identity.source_generation
            || self.view.playback.as_ref().is_none_or(|p| {
                p.generation != snapshot.generation
                    || p.source_session != identity.source_generation
            })
            || source.0.anchor.id() != predecessor.track
            || selected.selected_queue.map(CollectionId::Queue) != Some(stamp.id)
            || !matches!(
                expected.state(),
                boundary::State::Ineligible | boundary::State::Eligible
            )
        {
            return Err(io::Error::other("Original Queue/action/task proof changed"));
        }
        let facts = source.0.technical.as_ref().clone();
        let candidate = candidate
            .map(|source| {
                let member = self
                    .queues
                    .successor
                    .filter(|m| m.track == source.anchor.id())
                    .ok_or_else(|| {
                        io::Error::other("Candidate is not the original resolved Queue member")
                    })?;
                Ok::<_, io::Error>((member, source.technical.as_ref().clone()))
            })
            .transpose()?;
        let policy = self.queue_repeat_policy()?;
        let word = policy.load();
        Ok(QueueBoundaryRegistration {
            action,
            generation: snapshot.generation,
            expected,
            session: session.clone(),
            policy,
            policy_word: word,
            identity,
            track: predecessor.track,
            facts,
            proof: crate::worker::playback_authority::BoundaryProof {
                session: Arc::downgrade(&session),
                authorization: expected.authorization(),
                selected,
                stamp,
                predecessor,
                candidate,
            },
        })
    }
    fn queue_acknowledge(&mut self, acknowledgment: QueueAcknowledgment) {
        self.view.queues.acknowledge(acknowledgment);
        self.collection_record_ack(Some(acknowledgment));
    }
    fn queue_journal_path(&self) -> PathBuf {
        self.paths.data_dir().join("queue-operation.json")
    }
    fn queue_read_journal(&self) -> io::Result<Option<Vec<u8>>> {
        let path = self.queue_journal_path();
        self.paths.validate_data_path(&path)?;
        let file = match std::fs::File::open(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let mut bytes = Vec::new();
        file.take(JOURNAL_LIMIT as u64 + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() > JOURNAL_LIMIT {
            return Err(io::Error::other("Queue recovery record exceeds its bound"));
        }
        Ok(Some(bytes))
    }
    fn queue_write_journal(&mut self) -> io::Result<()> {
        let job = self
            .queues
            .job
            .as_ref()
            .ok_or_else(|| io::Error::other("No queue publication owner"))?;
        let receipt = match job
            .draft
            .ok_or_else(|| io::Error::other("No prepared queue receipt"))?
        {
            PreparedDraft::Primitive(token) => token.receipt(),
            PreparedDraft::Action(token) => token.receipt(),
        };
        let record = RecoveryRecord {
            schema: 1,
            receipt: receipt
                .encode_recovery(&self.paths)
                .map_err(io::Error::other)?,
            operation: job.operation,
            action: job.ticket.0.max(job.action),
        };
        record.receipt(&self.paths)?;
        let bytes = serde_json::to_vec(&record)?;
        if bytes.len() > JOURNAL_LIMIT {
            return Err(io::Error::other("Queue recovery record exceeds its bound"));
        }
        let path = self.queue_journal_path();
        self.paths.validate_data_path(&path)?;
        // A prior/partial record is preserved. No replacement, truncation,
        // fallback location or blind retry is possible on this path.
        let mut file = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(path)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        self.queues.journal = Some(bytes);
        Ok(())
    }
    fn queue_clear_journal(&mut self) -> io::Result<()> {
        let Some(expected) = self.queues.journal.as_ref() else {
            return Ok(());
        };
        if self.queue_read_journal()?.as_ref() != Some(expected) {
            return Err(io::Error::other(
                "Queue recovery record changed; existing bytes are preserved",
            ));
        }
        let path = self.queue_journal_path();
        self.paths.validate_data_path(&path)?;
        std::fs::remove_file(path)?;
        self.queues.journal = None;
        Ok(())
    }
    /// Successful transfer may still be in the shared command mailbox or in
    /// the reserved completion slot. Retain that same affine owner before Error
    /// publication retires ordinary commands; never create a replacement action.
    fn queue_retain_failed_preparation(&mut self, text: &str, wait_for_mailbox: bool) {
        if self.queues.completion.is_none() {
            // Ordinary failure can run under the short publication fence on
            // this same mutex. Final checkpoint has no such fence and waits
            // for any in-progress public admission before its last disposition.
            let commands = if wait_for_mailbox {
                Some(
                    self.shared
                        .commands
                        .lock()
                        .unwrap_or_else(|e| e.into_inner()),
                )
            } else {
                match self.shared.commands.try_lock() {
                    Ok(commands) => Some(commands),
                    Err(std::sync::TryLockError::Poisoned(error)) => Some(error.into_inner()),
                    Err(std::sync::TryLockError::WouldBlock) => None,
                }
            };
            let transferred = commands.and_then(|mut commands| {
                let index = commands.iter().position(|(_, command)| {
                    matches!(
                        command,
                        Command::Queue(
                            QueueCommand::PreparedTemporary { .. }
                                | QueueCommand::PreparedAction { .. }
                        )
                    )
                });
                index.and_then(|index| commands.remove(index))
            });
            if let Some((_, Command::Queue(command))) = transferred {
                let intent = command.prepared_intent().unwrap();
                self.queues.completion =
                    Some((intent.action, intent.ticket, Intent::Command(command)));
                self.queues.preparing = None;
            }
        }
        let acknowledgment =
            if let Some(job) = self.queues.job.as_mut().filter(|job| job.preparation) {
                job.failed = true;
                Some(QueueAcknowledgment {
                    ticket: job.ticket,
                    operation: job.operation,
                    outcome: QueueOutcome::Failed,
                })
            } else {
                self.queues
                    .completion
                    .as_ref()
                    .map(|(_, ticket, _)| QueueAcknowledgment {
                        ticket: *ticket,
                        operation: 0,
                        outcome: QueueOutcome::Failed,
                    })
            };
        if let Some(acknowledgment) = acknowledgment {
            self.view
                .queues
                .preparation_cleanup_error
                .get_or_insert_with(|| bounded_error(text));
            if self.queues.preparation_failure_ack != Some(acknowledgment.ticket) {
                self.queues.preparation_failure_ack = Some(acknowledgment.ticket);
                self.queue_acknowledge(acknowledgment);
            }
        }
    }
    fn queue_fail(&mut self, text: &str) {
        self.retire_queue_display();
        self.view.queues.persistence_error = Some(bounded_error(text));
        self.fail(text);
        self.queues.halted = true;
        self.queue_retain_failed_preparation(text, false);
        let retained = self.queues.job.as_ref().is_some_and(|job| job.preparation);
        if !retained {
            self.queues.phase = Phase::Idle;
        }
        let acknowledgment = self
            .queues
            .job
            .as_ref()
            .filter(|job| job.external && !job.preparation)
            .map(|job| QueueAcknowledgment {
                ticket: job.ticket,
                operation: job.operation,
                outcome: QueueOutcome::Failed,
            });
        // A Failed acknowledgment disposes the UI action, not SQL ownership.
        // Keep the original affine command and receipt on terminal failure.
        if !retained {
            self.queues.job = None;
        }
        if let Some(acknowledgment) = acknowledgment {
            self.queue_acknowledge(acknowledgment);
        }
        self.view.queues.busy = false;
        self.queues.prepared = None;
        self.retire();
        self.stop();
        self.view.queues.restored = false;
        self.fail(text);
    }
    fn queue_enqueue(&mut self, intent: Intent) -> bool {
        if self.queues.halted || self.view.library_failure.is_some() {
            return false;
        }
        if self.queues.commands.len() == ACTION_CAPACITY {
            self.fail("Queue operations are busy; wait for the current operation.");
            return false;
        }
        let retained = matches!(
            intent,
            Intent::Automatic(_) | Intent::TerminalFallback { .. }
        )
        .then(|| self.capture_queue_display());
        self.queues
            .commands
            .push_back((self.action, QueueTicket(0), intent));
        if let Some(retained) = retained {
            self.queues.retained_display = retained;
        }
        true
    }
    fn queue_audio_fail(&mut self, text: &str) {
        if self.queues.phase == Phase::Admit
            && let Some(job) = self.queues.job.as_ref()
            && let Some(SettingsRestart::Equalizer(target)) = job.settings_apply
            && job.action == self.shared.latest_action.load(Ordering::Acquire)
            && self.deferred_eq_revision() == Some(target.revision)
        {
            self.view.eq.audio_message = crate::eq_contract::EqNotice::apply_rejected(
                target.revision,
                bounded_error(&format!("EQ settings remain saved. Playback could not restart: {text}")),
            );
        }
        self.retire_queue_display();
        self.fail(text);
        self.view.queues.restored = false;
        self.queues.phase = Phase::Done;
        if let Some(job) = self.queues.job.as_mut() {
            job.failed = true;
        }
        self.queues.prepared = None;
        self.source = None;
        self.retire();
        self.playback_intent = PlaybackIntent::Paused;
        self.queues.effective = DesiredState::Paused;
    }
    /// Source invalidation is not EOF. Retirement has already obtained the final
    /// consumed identity before this disposition; no neighbor receives authority.
    fn queue_lost_current(&mut self, text: &str) {
        self.retire_queue_display();
        self.fail(text);
        let current_action = self.queues.job.as_ref().unwrap().action
            == self.shared.latest_action.load(Ordering::Acquire);
        if current_action {
            self.playback_intent = PlaybackIntent::Paused;
            self.queues.effective = DesiredState::Stopped;
        }
        self.selected_source = None;
        self.frozen = None;
        self.queues.current = None;
        self.queues.candidate = None;
        self.queues.target = None;
        self.queues.library_dirty = false;
        self.view.queues.current = None;
        self.view.queues.target = None;
        self.view.queues.restored = false;
        self.view.playing = None;
        self.view.playing_title = "Nothing playing".into();
        self.view.playing_artist = "".into();
        self.view.duration_frames = None;
        self.view.sample_rate = 0;
        let job = self.queues.job.as_mut().unwrap();
        job.old = None;
        job.cursor = None;
        job.member = None;
        job.desired = DesiredState::Stopped;
        job.failed = true;
        // Refresh presentation only. A lost target is not a playable witness;
        // fresh selected membership/count must reach the root independently.
        job.catalog_only = true;
        job.presentation_refresh = true;
        job.presentation_next = Phase::Done;
        self.queues.phase = Phase::Reload;
    }
    /// One refresh of read-only admission under the same original intent. The
    /// identity check must retain the collection/head/content and original track.
    /// A stale checkpoint resumes at Cursor; its mutation is never dispatched again.
    fn queue_refresh_read(&mut self, phase: Phase) -> bool {
        let Some(job) = self.queues.job.as_ref() else {
            return false;
        };
        if !(matches!(job.intent, Intent::Resume | Intent::Reconcile)
            || job.rejected_switch || job.settings_apply.is_some())
            || job.draft.is_some()
            || !matches!(
                phase,
                Phase::Cursor
                    | Phase::Ordinal
                    | Phase::Pin
                    | Phase::Neighbor
                    | Phase::ValidateCursor
                    | Phase::Checkpoint
                    | Phase::Admit
            )
        {
            return false;
        }
        let stamp = job.destination.or(self.queues.active);
        let track = job
            .old
            .as_ref()
            .or(job.cursor.as_ref())
            .map(|c| c.track)
            .or(job.member.map(|m| m.track));
        if job.refreshed_read
            || job.action != self.shared.latest_action.load(Ordering::Acquire)
            || stamp.is_none_or(|s| s.library_revision == self.library.database_generation())
            || track.is_none()
        {
            self.queue_lost_current("Queue admission changed again or was superseded; playback stopped without replay. Try the current selection again.");
            return true;
        }
        let resume = if phase == Phase::Checkpoint && job.rejected_switch {
            Phase::ValidateCursor
        } else if phase == Phase::Checkpoint && matches!(job.intent, Intent::Checkpoint) {
            Phase::Done
        } else if phase == Phase::Checkpoint {
            Phase::Cursor
        } else if phase == Phase::Admit {
            Phase::Source
        } else {
            phase
        };
        self.retire();
        self.queues.prepared = None;
        let job = self.queues.job.as_mut().unwrap();
        job.refreshed_read = true;
        job.read_recovery = Some((resume, stamp.unwrap(), track.unwrap()));
        self.queues.phase = Phase::RefreshIdentity;
        true
    }
    /// A typed Select rejection acknowledges rollback, unlike an unknown SQL
    /// failure. Keep its ticket/final departing cursor, but never retry Select
    /// or acquire another target. Only a fresh selected-source checkpoint runs.
    fn queue_reject_switch(
        &mut self,
        phase: Phase,
        error: crate::collections::CollectionError,
    ) -> bool {
        use crate::collections::CollectionError;
        let Some(job) = self.queues.job.as_mut() else {
            return false;
        };
        if phase != Phase::Commit
            || job.committed
            || job.draft.is_some()
            || !matches!(job.intent, Intent::Command(QueueCommand::Select(_)))
            || !matches!(
                error,
                CollectionError::Stale
                    | CollectionError::MissingCollection
                    | CollectionError::InvalidCursor
            )
        {
            return false;
        }
        let current = job.action == self.shared.latest_action.load(Ordering::Acquire);
        job.intent = Intent::Checkpoint;
        job.rejected_switch = true;
        job.failed = true;
        job.destination = None;
        job.desired = DesiredState::Stopped;
        self.queues.phase = Phase::CommitState;
        self.queues.catalog_dirty = true;
        if current {
            self.queues.effective = DesiredState::Stopped;
            self.playback_intent = PlaybackIntent::Paused;
        }
        self.fail(
            "Queue switch input changed; playback was stopped. Select a queue or Play again.",
        );
        true
    }
    pub(super) fn queue_command(&mut self, command: QueueCommand) {
        self.queue_command_at(QueueTicket(self.action), command);
    }
    pub(super) fn queue_command_at(&mut self, ticket: QueueTicket, command: QueueCommand) {
        let retained = match &command {
            QueueCommand::PlayMember { stamp, .. } if Some(*stamp) == self.queues.active => {
                self.capture_queue_display()
            }
            _ => None,
        };
        if !matches!(
            command,
            QueueCommand::Refresh
                | QueueCommand::Preferences { .. }
                | QueueCommand::ReadbackPreferences { .. }
        ) {
            self.retire_queue_display();
        }
        match command {
            QueueCommand::PreparationStarted(destination) => {
                self.queues.preparing = Some(ticket);
                if destination == PreparedDestination::Temporary {
                    self.action = ticket.0;
                }
            }
            QueueCommand::PreparationRetired(intent) => {
                self.queues.preparing = None;
                *self
                    .shared
                    .queue_preparation
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = None;
                self.queue_acknowledge(QueueAcknowledgment {
                    ticket: intent.ticket,
                    operation: 0,
                    outcome: QueueOutcome::Superseded,
                });
            }
            QueueCommand::Preferences {
                expected_revision,
                draft,
            } => {
                let request = self.next_request();
                let prepared = self.queue_policy_save_precheck(expected_revision, draft);
                match prepared.and_then(|()| {
                    self.start_playback_preferences_save(request, expected_revision, draft)
                }) {
                    Ok(()) => {
                        self.view.queues.preference_request = request;
                        self.view.queues.preference_pending = true;
                        self.queues.preference_action = Some(ticket.0);
                    }
                    Err(error) => {
                        self.fail(&error.to_string());
                        self.queue_acknowledge(QueueAcknowledgment {
                            ticket,
                            operation: 0,
                            outcome: QueueOutcome::Failed,
                        });
                    }
                }
            }
            QueueCommand::ReadbackPreferences { request_id } => {
                if let Err(error) = self.retry_uncertain_playback_preferences_readback(request_id) {
                    self.fail(&error.to_string());
                    self.queue_acknowledge(QueueAcknowledgment {
                        ticket,
                        operation: 0,
                        outcome: QueueOutcome::Failed,
                    });
                } else {
                    self.view.queues.preference_pending = true;
                    self.queues.preference_action = Some(ticket.0);
                }
            }
            command => {
                let explicit_play = matches!(
                    command,
                    QueueCommand::PlayRow(_) | QueueCommand::PlayMember { .. }
                );
                let prepared = command.prepared_intent().is_some();
                if prepared {
                    self.queues.preparing = None;
                }
                let (action, ticket) = command
                    .prepared_intent()
                    .map_or((self.action, ticket), |i| (i.action, i.ticket));
                if command.prepared_intent().is_some()
                    && action == self.shared.latest_action.load(Ordering::Acquire)
                {
                    self.action = action;
                }
                if prepared {
                    // One slot reserved by begin; transferred drafts never fall
                    // out of ownership when the ordinary intent FIFO is full.
                    self.queues.completion = Some((action, ticket, Intent::Command(command)));
                    if self.queues.halted || self.view.library_failure.is_some() {
                        let error =
                            self.view
                                .queues
                                .persistence_error
                                .clone()
                                .unwrap_or_else(|| {
                                    bounded_error(
                                        "Queue authority terminated before preparation job start.",
                                    )
                                });
                        self.queue_retain_failed_preparation(&error, false);
                    }
                } else if self.queue_enqueue(Intent::Command(command)) {
                    if explicit_play {
                        self.queues.retained_display = retained;
                    }
                    if explicit_play {
                        self.playback_operation = None;
                        self.playback_intent = PlaybackIntent::Playing;
                    }
                    let last = self.queues.commands.back_mut().unwrap();
                    last.0 = action;
                    last.1 = ticket;
                } else {
                    self.queue_acknowledge(QueueAcknowledgment {
                        ticket,
                        operation: 0,
                        outcome: QueueOutcome::Failed,
                    });
                }
            }
        }
    }
    pub(super) fn queue_play(&mut self) -> TransportOutcome {
        if self.view.sources.removing
            || self.library_playback_unavailable()
            || self.output_teardown_unavailable()
            || self.queues.halted
        {
            return TransportOutcome::Rejected(TransportRejection::Unavailable);
        }
        // A playing target with an older library stamp has not proved that
        // its source is still present. Retain explicit Play for reconciliation.
        if self.queues.active.is_some_and(|stamp| {
            stamp.library_revision == self.library.database_generation()
        })
            && self.playback_intent == PlaybackIntent::Playing
            && self.queues.commands.is_empty()
            && self.queues.preparing.is_none()
            && self.queues.completion.is_none()
            && self.source.is_none()
            && self.pending_seek.is_none()
            && self.retiring.is_none()
            && self.queues.target.is_some_and(|target| {
                self.view.playback.as_ref().is_some_and(|snapshot| {
                    target.generation == snapshot.generation
                        && matches!(snapshot.state, DeviceState::Playing | DeviceState::Draining)
                })
            })
        {
            if let Some(job) = self.queues.job.as_mut()
                && self.queues.target.is_some_and(|target| target.operation == job.operation)
            {
                // The same published target already started. Keep the
                // original job's remaining acknowledgments on the accepted
                // action so its commit is not treated as superseded.
                job.action = self.action;
            }
            return TransportOutcome::Accepted;
        }
        if self.queues.active.is_some()
            && self.queues.effective != DesiredState::Stopped
            && self.selected_source.is_some()
            && let Some(player) = &self.playback
            && player.snapshot().state != DeviceState::Ended
            && let Err(error) = player.check_resume()
        {
            self.fail(&error.to_string());
            return TransportOutcome::Rejected(TransportRejection::Control);
        }
        // Toolbar resumes the selected queue, irrespective of library focus.
        // Row activation explicitly takes the one-row temporary replacement path.
        let intent = if self.queues.active.is_some() {
            Intent::Resume
        } else if let Some(track) = self.view.selected {
            Intent::Command(QueueCommand::PlayRow(track))
        } else {
            self.fail("Select a track before pressing Play.");
            return TransportOutcome::Rejected(TransportRejection::NoSelection);
        };
        if self.queue_enqueue(intent) {
            self.playback_intent = PlaybackIntent::Playing;
            // Only admission of the queued target can bind its output operation.
            self.playback_operation = None;
            self.retain_queue_display_for_action();
            TransportOutcome::Accepted
        } else {
            TransportOutcome::Rejected(TransportRejection::Control)
        }
    }
    fn settings_restart_origin(&self) -> Option<SettingsApplyTarget<()>> {
        let playback = self.view.playback.as_ref()?;
        let source = &self.selected_source.as_ref()?.0;
        (self.view.state == ApplicationState::Ready
            && self.audio_capture.is_none()
            && self.view.audio.session.active().is_some()
            && self.playback_intent == PlaybackIntent::Playing
            && matches!(playback.state, DeviceState::Playing | DeviceState::Draining)
            && playback.seek_available
            && playback.failure.is_none()
            && playback.teardown_failure.is_none()
            && self.view.playing == Some(source.anchor.id())
            && self.view.library_failure.is_none()
            && !self.view.sources.removing
            && !self.shared.closing.load(Ordering::Acquire)
            && self.action == self.shared.latest_action.load(Ordering::Acquire)
            && self.playback.is_some()
            && self.retiring.is_none()
            && self.pending_seek.is_none()
            && self.navigation.is_none()
            && self.pending_start.is_none()
            && self.source.is_none()
            && self.queues.active.is_some()
            && self.queues.target.is_some()
            && !self.queues.halted
            && !self.queues.shutting_down)
            .then_some(SettingsApplyTarget {
                revision: (),
                generation: playback.generation,
                source_session: playback.source_session,
                transport_action: self.action,
            })
    }
    fn queue_settings_restart_available(&self) -> bool {
        self.queues.preparing.is_none()
            && self.queues.completion.is_none()
            && self.queues.commands.is_empty()
            && self.queues.job.as_ref().is_none_or(|job| {
                matches!(job.intent, Intent::Checkpoint | Intent::Boundary | Intent::Successor | Intent::Verify)
            })
    }
    fn audio_apply_origin(&self) -> Option<AudioApplyTarget> {
        let audio = &self.view.audio;
        if audio.save_state != AudioSaveState::Committed || !audio.session.pending() {
            return None;
        }
        Some(self.settings_restart_origin()?.with_revision(audio.session.saved().revision))
    }
    fn deferred_eq_revision(&self) -> Option<crate::eq_contract::DocumentRevision> {
        let eq = &self.view.eq;
        let revision = eq.saved.revision;
        (eq.desired.revision == revision
            && eq.deferred.is_some_and(|status| {
                status.document == revision
                    && status.start == crate::eq_contract::DeferredStartState::AwaitingNewPlayback
            })).then_some(revision)
    }
    fn eq_apply_origin(&self) -> Option<EqApplyTarget> {
        Some(self.settings_restart_origin()?.with_revision(self.deferred_eq_revision()?))
    }
    fn settings_apply_origin_matches(&self, target: SettingsRestart) -> bool {
        match target {
            SettingsRestart::Audio(target) => self.audio_apply_origin() == Some(target),
            SettingsRestart::Equalizer(target) => self.eq_apply_origin() == Some(target),
        }
    }
    pub(super) fn queue_audio_apply_target(&self) -> Option<AudioApplyTarget> {
        if !self.queue_settings_restart_available() {
            return None;
        }
        let target = self.audio_apply_origin()?;
        let save = self.shared.metadata_save.lock().unwrap_or_else(|e| e.into_inner());
        save.audio.is_none().then_some(target)
    }
    pub(super) fn queue_eq_apply_target(&self) -> Option<EqApplyTarget> {
        if !self.queue_settings_restart_available() {
            return None;
        }
        let target = self.eq_apply_origin()?;
        let save = self.shared.eq.lock().unwrap_or_else(|e| e.into_inner());
        (!save.save_pending()).then_some(target)
    }
    pub(super) fn queue_applying_settings_revisions(
        &self,
    ) -> (Option<u64>, Option<crate::eq_contract::DocumentRevision>) {
        let latest = self.shared.latest_action.load(Ordering::Acquire);
        let target = self.queues.job.as_ref()
            .filter(|job| job.action == latest && !job.failed && !job.cancelled)
            .and_then(|job| job.settings_apply)
            .or_else(|| self.queues.commands.iter().find_map(|(action, _, intent)| match intent {
                Intent::ApplySettings(target) if *action == latest => Some(*target),
                _ => None,
            }));
        match target {
            Some(SettingsRestart::Audio(target)) => (Some(target.revision), None),
            Some(SettingsRestart::Equalizer(target)) => (None, Some(target.revision)),
            None => (None, None),
        }
    }
    pub(super) fn queue_apply_settings(&mut self, target: SettingsRestart) {
        if self.settings_apply_origin_matches(target) {
            // Keep the accepted request behind earlier queue work. Pending
            // saves are checked again under the actual retirement fence.
            self.queue_enqueue(Intent::ApplySettings(target));
        }
    }
    pub(super) fn queue_activate(&mut self, track: TrackId) {
        if self.action != self.shared.latest_action.load(Ordering::Acquire) {
            return;
        }
        // Row activation has its own acknowledgment. Since unstarted internal
        // PlayRow work owns no SQL or output, replace it before testing capacity.
        self.queues.commands.retain(|(_, ticket, intent)| {
            ticket.0 != 0 || !matches!(intent, Intent::Command(QueueCommand::PlayRow(_)))
        });
        if self.queues.active.is_some_and(|active| {
            active.library_revision == self.library.database_generation()
                && self.view.queues.rows.iter().any(|row| {
                    row.stamp == active && row.temporary && row.count == Some(1)
                })
        }) && self.view.playing == Some(track)
            && self.source.is_none()
            && self.navigation.is_none()
            && self.pending_seek.is_none()
            && self.retiring.is_none()
            && self.queues.preparing.is_none()
            && self.queues.completion.is_none()
            && self.queues.commands.iter().all(|(action, _, intent)| {
                *action < self.action
                    && matches!(intent, Intent::Command(QueueCommand::PlayRow(_)))
            })
            && self.queues.job.as_ref().is_none_or(|job| {
                !job.failed
                    && !job.cancelled
                    && (job.catalog_only && !job.external
                        || matches!(job.intent, Intent::Successor | Intent::Boundary)
                        || matches!(job.intent, Intent::Checkpoint)
                            && !job.checkpoint_resets_position()
                            && matches!(self.queues.phase, Phase::Playing | Phase::Checkpoint)
                        || job.member.is_some_and(|member| member.track == track)
                            && job.destination == self.queues.active)
            })
            && let Some(snapshot) = self.view.playback.as_ref()
            && self.queues.target.is_some_and(|target| {
                target.generation == snapshot.generation
                    && target.source_session == snapshot.source_session
            })
            && snapshot.position_frames == 0
            && snapshot.played_position_frames == 0
            && matches!(snapshot.state, DeviceState::Playing | DeviceState::Draining)
        {
            // The singleton Temporary Queue already represents this exact
            // start-at-zero action. Background reads can own SQL without
            // holding the current member. Speculation retains its original
            // action and will drain/revalidate under its normal fence.
            let generation = snapshot.generation;
            if let Some(job) = &mut self.queues.job
                && !matches!(job.intent, Intent::Successor | Intent::Boundary)
            {
                job.action = self.action;
            }
            self.bind_playback_operation(generation);
            self.playback_intent = PlaybackIntent::Playing;
            return;
        }
        #[cfg(test)]
        if self.view.playing == Some(track)
            && self.view.playback.as_ref().is_some_and(|s| s.played_position_frames == 0)
            && std::env::var_os("KOUPHONIC_TEST_TRACE_ROW_ACTIVATION").is_some()
        {
            eprintln!(
                "Row activation replaced unconsumed output: action={} phase={:?} job={:?} active={:?} target={:?} position={:?} source={} navigation={} seek={} retiring={} preparing={} completion={} commands={}",
                self.action,
                self.queues.phase,
                self.queues.job.as_ref().map(|j| {
                    (j.operation, j.action, &j.intent, j.member, j.destination, j.failed, j.cancelled, j.catalog_only, j.external)
                }),
                self.queues.active,
                self.queues.target,
                self.view.playback.as_ref().map(|s| {
                    (s.generation, s.source_session, s.state, s.position_frames, s.played_position_frames)
                }),
                self.source.is_some(),
                self.navigation.is_some(),
                self.pending_seek.is_some(),
                self.retiring.is_some(),
                self.queues.preparing.is_some(),
                self.queues.completion.is_some(),
                self.queues.commands.len(),
            );
        }
        self.queue_command_at(QueueTicket(0), QueueCommand::PlayRow(track));
    }
    pub(super) fn queue_navigate(&mut self, direction: Navigation) {
        if self.view.sources.removing || self.output_teardown_unavailable() {
            return;
        }
        let retained = self.capture_queue_display();
        if self.queue_enqueue(Intent::Skip(direction)) {
            self.queues.retained_display = retained;
        }
    }
    fn queue_effective_state(&self) -> DesiredState {
        self.queues.effective
    }
    fn queue_launch_state(&self) -> DesiredState {
        // Recovery readback grants no new transport intent. A control already
        // admitted this launch takes precedence over the saved autoplay default.
        if self.shared.latest_action.load(Ordering::Acquire) != 0 {
            self.queue_effective_state()
        } else if self.saved_playback_preferences().launch_autoplay {
            DesiredState::Playing
        } else {
            DesiredState::Stopped
        }
    }
    pub(super) fn queue_stoppable(&self) -> Option<bool> {
        if self.queues.active.is_none()
            && self.queues.job.is_none()
            && self.queues.commands.is_empty()
        {
            return None;
        }
        Some(
            self.queues.effective == DesiredState::Playing
                || self.queue_continuation_pending()
                || (self.playback_intent == PlaybackIntent::Playing
                    && self.action == self.shared.latest_action.load(Ordering::Acquire)
                    && self.queue_automatic_restart_pending(self.action, None))
                || self.queues.commands.iter().any(|(action, _, intent)| {
                    *action == self.shared.latest_action.load(Ordering::Acquire)
                        && matches!(
                            intent,
                            Intent::Resume
                                | Intent::Command(
                                    QueueCommand::PlayRow(_)
                                        | QueueCommand::PlayMember { .. }
                                        | QueueCommand::PreparedTemporary { .. }
                                        | QueueCommand::PreparedAction { .. }
                                )
                        )
                }),
        )
    }
    pub(super) fn queue_checkpoint_allows_play(&self) -> bool {
        self.queue_owned_handoff_allows_play() || self.queue_ordinary_checkpoint_allows_play()
    }
    /// Preserve controls through owned handoff work, not through arbitrary busy
    /// Queue jobs. The consumed display is a presentation witness only; every
    /// actual command still goes through original action/SQL/output admission.
    fn queue_owned_handoff_allows_play(&self) -> bool {
        let Some((_, _, display)) = self.capture_queue_display() else {
            return false;
        };
        let Some(job) = self.queues.job.as_ref() else {
            return false;
        };
        let latest = self.shared.latest_action.load(Ordering::Acquire);
        let consumed_target = self.queues.current == job.member
            && self.queues.current.is_some()
            && self.view.playback.as_ref().is_some_and(|p| {
                self.queues.target.is_some_and(|t| {
                    t.generation == p.generation && t.source_session == p.source_session
                })
            });
        let owned = match job.intent {
            Intent::TerminalFallback {
                stamp, predecessor, ..
            } => stamp == display.stamp && (predecessor == display.member || consumed_target),
            Intent::Seek => true,
            Intent::Successor | Intent::Boundary => self.queue_continuation_pending(),
            _ => false,
        };
        owned
            && self.queues.boundary.enabled
            && self.view.queues.busy
            && self.playback_intent == PlaybackIntent::Playing
            && job.desired == DesiredState::Playing
            && job.action == latest
            && self.action == latest
            && !job.failed
            && !job.cancelled
            && !job.rejected_switch
            && job.draft.is_none()
            && !job.committed
            && job.publication_error.is_none()
            && self.queues.commands.is_empty()
            && self.queues.completion.is_none()
            && self.queues.preparing.is_none()
            && self.navigation.is_none()
            && self.pending_seek.is_none()
            && self
                .shared
                .queue_preparation
                .try_lock()
                .is_ok_and(|pending| pending.is_none())
            && self.shared.commands.try_lock().is_ok_and(|commands| {
                !commands
                    .iter()
                    .any(|(_, command)| matches!(command, Command::Queue(_)))
            })
    }
    fn queue_ordinary_checkpoint_allows_play(&self) -> bool {
        let latest = self.shared.latest_action.load(Ordering::Acquire);
        self.view.queues.busy
            && self.view.state == ApplicationState::Ready
            && self.view.library_failure.is_none()
            && !self.queues.halted
            && !self.queues.shutting_down
            && !self.shared.closing.load(Ordering::Acquire)
            && self.queues.active.is_some()
            && self.queues.commands.is_empty()
            && self.queues.completion.is_none()
            && self.queues.preparing.is_none()
            && self
                .shared
                .queue_preparation
                .try_lock()
                .is_ok_and(|pending| pending.is_none())
            && self.shared.commands.try_lock().is_ok_and(|commands| {
                !commands
                    .iter()
                    .any(|(_, command)| matches!(command, Command::Queue(_)))
            })
            && self.source.is_none()
            && self.pending_start.is_none()
            && self.pending_seek.is_none()
            && self.navigation.is_none()
            && self.retiring.is_none()
            && self.action == latest
            && matches!(self.queues.phase, Phase::Checkpoint | Phase::Done)
            && self.queues.job.as_ref().is_some_and(|job| {
                matches!(job.intent, Intent::Checkpoint)
                    && job.action == latest
                    && job.old.is_some()
                    && job.retirement.is_none()
                    && !job.failed
                    && !job.cancelled
                    && !job.committed
                    && !job.rejected_switch
            })
    }
    pub(super) fn queue_control_state(&mut self, desired: DesiredState) {
        self.retire_queue_display();
        self.queues.effective = desired;
        self.queues.control_action = Some((self.action, desired));
        if desired == DesiredState::Stopped
            && (!self.queues.initialized
                || self.queues.job.as_ref().is_some_and(|job| {
                    matches!(job.intent, Intent::Launch | Intent::Recover(_))
                }))
        {
            self.queues.launch_reset_position = true;
            if let Some(job) = &mut self.queues.job {
                job.reset_position = true;
            }
        }
        if desired == DesiredState::Stopped
            && let Some(job) = self.queues.job.as_mut()
        {
            if job.settings_apply.is_some()
                || matches!(job.intent, Intent::Resume | Intent::Reconcile | Intent::TerminalFallback { .. })
            {
                job.reset_position = true;
            }
            if job.rejected_switch
                || (!job.committed
                    && matches!(job.intent, Intent::Command(QueueCommand::Select(_))))
            {
                // Preserve an accepted Stop even if a later Pause/Select supersedes
                // its control scalar before the rejected switch is checkpointed.
                job.switch_stop = true;
            }
        }
    }
    fn queue_cursor_at(&self, frame: u64) -> Option<QueueCursor> {
        let (source, _, _) = self.selected_source.as_ref()?;
        let cursor = QueueCursor {
            track: source.anchor.id(),
            consumed_frames: frame,
            sample_rate: source.sample_rate,
            channels: source.channels,
            total_frames: source.duration_frames,
            object_key: source.path_key.clone(),
            file_bytes: source.file_bytes,
            modified_ns: source.modified_ns,
            stream_fingerprint: source.technical.stream.fingerprint().ok()?,
        };
        cursor.validate().ok()?;
        Some(cursor)
    }
    fn queue_checkpoint_frame(&self, snapshot: &DeviceSnapshot) -> Option<u64> {
        let (source, _, _) = self.selected_source.as_ref()?;
        if self.pending_seek.is_some()
            || self.source.is_some()
            || self.retiring.is_some()
            || self.view.playing != Some(source.anchor.id())
        {
            return None;
        }
        let frame = if snapshot.requested_position_frames.is_some() {
            // A scalar request alone is not checkpoint authority. The original
            // facade must retain this exact settled source/control origin.
            self.playback
                .as_ref()?
                .settled_checkpoint_origin(snapshot)?
                .frame
        } else {
            snapshot.position_frames
        };
        Some(frame)
    }
    fn queue_checkpoint_cursor(&self, snapshot: &DeviceSnapshot) -> Option<QueueCursor> {
        self.queue_cursor_at(self.queue_checkpoint_frame(snapshot)?)
    }
    fn queue_checkpoint_observation(&self, snapshot: &DeviceSnapshot) -> Option<CheckpointObservation> {
        Some(CheckpointObservation {
            stamp: self.queues.active?,
            track: self.selected_source.as_ref()?.0.anchor.id(),
            generation: snapshot.generation,
            source_session: snapshot.source_session,
            frame: self.queue_checkpoint_frame(snapshot)?,
        })
    }
    fn queue_retired_cursor(
        &mut self,
        receipt: TargetRetirement,
        retain_control: bool,
    ) -> Option<QueueCursor> {
        // First reconcile actual A/B consumption, retaining its distinct history.
        if let Some(identity) = receipt.consumed_identity
            && let Some(mut snapshot) = self.view.playback.clone()
        {
            snapshot.source_session = identity.source_generation;
            snapshot.generation = receipt.retired_generation;
            self.reconcile_consumed_source(&snapshot);
        }
        let (frame, provenance) = if let Some(origin) = receipt.control_origin.filter(|_| retain_control) {
            (
                origin.frame,
                match origin.kind {
                    crate::playback::device::ControlOriginKind::Stop => PositionProvenance::Stop,
                    _ => PositionProvenance::Requested,
                },
            )
        } else if let Some(frame) = receipt.consumed_frame {
            (frame, PositionProvenance::Consumed)
        } else {
            (receipt.validated_frame?, PositionProvenance::Validated)
        };
        self.view.queues.position_provenance = Some(provenance);
        self.queue_cursor_at(frame)
    }
    fn queue_start_job(&mut self, action: u64, intent: Intent) {
        self.queue_start_ticketed_job(action, QueueTicket(0), intent);
    }
    pub(super) fn queue_requires_registered_seek(&self) -> bool {
        self.queues.boundary.enabled && self.queues.active.is_some()
    }
    /// A departing source cannot supply Seek input for a replacement operation.
    /// A newly admitted target can be sought while Opening, before consumption.
    pub(super) fn queue_seek_projection_current(&self, snapshot: &DeviceSnapshot) -> bool {
        if !self.queue_requires_registered_seek() {
            return true;
        }
        if self.queues.halted
            || self.queues.shutting_down
            || !self.queues.commands.is_empty()
            || self.queues.preparing.is_some()
            || self.queues.completion.is_some()
        {
            return false;
        }
        if let Some(seek) = self.pending_seek.as_ref() {
            return seek.epoch == self.epoch
                && seek.session == snapshot.source_session
                && Some(seek.track) == self.view.playing;
        }
        let Some(job) = self.queues.job.as_ref() else {
            return true;
        };
        if job.failed || job.cancelled {
            return false;
        }
        match job.intent {
            Intent::Checkpoint
            | Intent::Successor
            | Intent::Boundary
            | Intent::Verify
            | Intent::Command(QueueCommand::Refresh) => true,
            _ => {
                self.queues.target.is_some_and(|target| {
                    target.operation == job.operation
                        && target.generation == snapshot.generation
                        && target.source_session == snapshot.source_session
                }) && job
                    .member
                    .or(self.queues.candidate)
                    .is_some_and(|member| Some(member.track) == self.view.playing)
            }
        }
    }
    pub(super) fn queue_seek_ready(&self) -> bool {
        self.queues.phase == Phase::Idle
            && self.queues.job.is_none()
            && self.queues.waiting.is_none()
            && self.queues.commands.is_empty()
            && !self.queue_boundary_unresolved_candidate()
            && !self.queues.halted
            && !self.queues.shutting_down
    }
    pub(super) fn queue_resume_seek(&mut self, frame: u64) -> Result<u64, DeviceControlError> {
        // The seek's existing source/action guards and actual original output
        // retirement precede this cut. Do not overwrite an accepted Queue RPC.
        if !self.queue_seek_ready() {
            return Err(DeviceControlError::Exhausted);
        }
        self.queue_boundary_retired();
        self.queue_start_job(self.action, Intent::Seek);
        let operation = self
            .queues
            .job
            .as_ref()
            .ok_or(DeviceControlError::Exhausted)?
            .operation;
        let result = self
            .playback
            .as_mut()
            .ok_or(DeviceControlError::NoSource)?
            .resume_registered_seek(frame, operation);
        match result {
            Ok(stamp) => {
                self.queues.target = Some(stamp);
                self.queues.phase = Phase::Target;
                Ok(stamp.generation)
            }
            Err(error) => {
                self.queues.phase = Phase::Done;
                Err(error)
            }
        }
    }
    fn queue_start_ticketed_job(&mut self, action: u64, ticket: QueueTicket, intent: Intent) {
        let (intent, settings_apply) = match intent {
            Intent::ApplySettings(target) => {
                if !self.settings_apply_origin_matches(target) {
                    return;
                }
                (Intent::Resume, Some(target))
            }
            intent => (intent, None),
        };
        // An unstarted play or automatic continuation owns no SQL or output
        // retirement yet. Prepared transfers still run their original cleanup.
        if (matches!(intent, Intent::Command(QueueCommand::PlayRow(_)))
            || ticket.0 == 0
                && matches!(
                    intent,
                    Intent::Resume | Intent::Automatic(_) | Intent::TerminalFallback { .. }
                ))
            && action != self.shared.latest_action.load(Ordering::Acquire)
        {
            if ticket.0 != 0 {
                self.queue_acknowledge(QueueAcknowledgment {
                    ticket,
                    operation: 0,
                    outcome: QueueOutcome::Superseded,
                });
            }
            return;
        }
        let continuation_capture = if matches!(intent, Intent::Successor) {
            self.queue_continuation_capture()
        } else {
            None
        };
        let terminal_probe = matches!(intent, Intent::TerminalFallback { .. });
        self.queues.sequence = match self.queues.sequence.checked_add(1) {
            Some(v) => v,
            None => {
                if matches!(&intent, Intent::Command(c) if c.prepared_intent().is_some()) {
                    self.queues.completion = Some((action, ticket, intent));
                }
                self.queue_fail("Queue operation sequence exhausted.");
                return;
            }
        };
        let fresh = !matches!(&intent, Intent::Command(c) if c.prepared_append().is_some() || c.prepared_creation())
            && matches!(
                intent,
                Intent::Command(
                    QueueCommand::PlayRow(_)
                        | QueueCommand::PlayMember { .. }
                        | QueueCommand::PreparedTemporary { .. }
                        | QueueCommand::PreparedAction { .. }
                )
            );
        let reason = match intent {
            Intent::Launch => TransitionReason::LaunchRestore,
            Intent::Skip(_) => TransitionReason::ManualSkip,
            // Toolbar Play starts fresh after Stop or a qualified rejection before any write.
            Intent::Resume
                if self.queues.effective == DesiredState::Stopped
                    || self.view.playback.as_ref().is_some_and(|snapshot| {
                        self.eq_retry_is_explicit_start(snapshot)
                    }) =>
            {
                TransitionReason::FreshStart
            }
            Intent::Resume => TransitionReason::Resume,
            Intent::Automatic(_) | Intent::TerminalFallback { .. } => {
                TransitionReason::AutomaticSuccessor
            }
            _ if fresh => TransitionReason::FreshStart,
            _ => TransitionReason::QueueRestore,
        };
        let desired = if fresh && action == self.shared.latest_action.load(Ordering::Acquire) {
            DesiredState::Playing
        } else if matches!(intent, Intent::Launch) {
            self.queue_launch_state()
        } else if matches!(intent, Intent::Resume)
            && action == self.shared.latest_action.load(Ordering::Acquire)
        {
            // This queued explicit Play remains authoritative after earlier
            // FIFO work restored a silent target and updated playback_intent.
            DesiredState::Playing
        } else if matches!(
            intent,
            Intent::Seek | Intent::Automatic(_) | Intent::TerminalFallback { .. }
        ) && self.playback_intent == PlaybackIntent::Playing
        {
            DesiredState::Playing
        } else {
            self.queue_effective_state()
        };
        self.queues.effective = desired;
        let operation = self.queues.sequence;
        if let Intent::TerminalFallback {
            stamp,
            predecessor,
            mode,
        } = intent
        {
            self.queue_tuple_restart_bind_operation(action, operation, stamp, predecessor, mode);
        }
        let external = ticket.0 != 0 && matches!(intent, Intent::Command(_));
        let preparation = matches!(&intent, Intent::Command(c) if c.prepared_intent().is_some());
        let reset_position = matches!(intent, Intent::Launch | Intent::Recover(_))
            && self.queues.launch_reset_position;
        // Ownership transfers before the first State RPC, whose failure must
        // not lose the token still held by the immutable original command.
        let draft = match &intent {
            Intent::Command(QueueCommand::PreparedTemporary { token, .. }) => {
                Some(PreparedDraft::Primitive(*token))
            }
            Intent::Command(QueueCommand::PreparedAction { prepared, .. }) => {
                Some(PreparedDraft::Action(prepared.token))
            }
            _ => None,
        };
        let phase = if settings_apply.is_some() { Phase::Retire } else { Phase::State };
        self.queues.job = Some(Job {
            operation,
            action,
            ticket,
            intent,
            repeat_mode: self.view.queues.preferences.repeat_mode,
            desired,
            reason,
            settings_apply,
            destination: None,
            member: None,
            cursor: None,
            old: None,
            draft,
            retirement: None,
            after: None,
            wrapped: false,
            catalog_only: false,
            cancelled: false,
            publication_error: None,
            external,
            preparation,
            failed: false,
            committed: false,
            inactive: false,
            reconcile: false,
            reset_position,
            restart_exhausted: false,
            refreshed_read: false,
            rejected_switch: false,
            switch_stop: false,
            read_recovery: None,
            presentation_refresh: false,
            presentation_scan: None,
            presentation_next: Phase::Done,
            verification: None,
            terminal_candidate: None,
            continuation_capture,
            terminal_probe,
            checkpoint_observation: None,
            checkpoint_requested_during_job: false,
        });
        self.queues.phase = phase;
        self.view.queues.operation = operation;
        self.view.queues.busy = true;
    }
    fn queue_request(&self) -> Option<R> {
        let q = &self.queues;
        let job = q.job.as_ref()?;
        let stamp = job.destination.or(q.active);
        Some(match q.phase {
            Phase::BoundaryState => R::State,
            Phase::BoundarySummary => R::Summary(stamp?.id),
            Phase::State | Phase::CommitState | Phase::Reload => R::State,
            Phase::Recover => {
                let Intent::Recover(receipt) = job.intent else {
                    return None;
                };
                R::RecoverOutcome(receipt)
            }
            Phase::Catalog => R::Queues,
            Phase::CatalogCount => R::BeginCount(job.destination?),
            Phase::CatalogScan => R::Scan(job.presentation_scan?),
            Phase::Inspect => match &job.intent {
                Intent::Command(QueueCommand::Select(id)) => R::Summary(CollectionId::Queue(*id)),
                _ => return None,
            },
            Phase::CleanBegin => R::Reclaim,
            Phase::Begin => R::Begin(SnapshotDestination::ReplaceTemporary),
            Phase::Prepare => {
                let Intent::Command(QueueCommand::PlayRow(track)) = job.intent else {
                    return None;
                };
                R::Prepare {
                    token: match job.draft? {
                        PreparedDraft::Primitive(t) => t,
                        _ => return None,
                    },
                    tracks: w::TrackBatch::new(&[track]).ok()?,
                }
            }
            Phase::Seal => R::Seal(match job.draft? {
                PreparedDraft::Primitive(t) => t,
                _ => return None,
            }),
            Phase::Release => R::Release(q.pin?),
            Phase::Commit => match &job.intent {
                Intent::Command(QueueCommand::Select(_)) => R::Select {
                    expected: q.state?,
                    target: job.destination?,
                    old: job.old.clone(),
                },
                Intent::Command(
                    QueueCommand::PlayRow(_)
                    | QueueCommand::PreparedTemporary { .. }
                    | QueueCommand::PreparedAction { .. },
                ) => match job.draft? {
                    PreparedDraft::Primitive(token) => R::PublishQueue {
                        token,
                        expected: q.state?,
                        old: job.old.clone(),
                    },
                    PreparedDraft::Action(token) => R::Action(if job.inactive {
                        w::actions::Request::Publish(token)
                    } else {
                        w::actions::Request::PublishQueue {
                            token,
                            expected: q.state?,
                            old: job.old.clone(),
                        }
                    }),
                },
                Intent::Command(QueueCommand::Delete(stamp)) => R::Delete {
                    stamp: *stamp,
                    expected: q.state?,
                },
                Intent::Command(QueueCommand::Append { stamp, track }) => R::AppendOne {
                    stamp: *stamp,
                    track: *track,
                },
                Intent::Command(QueueCommand::Create(name)) => R::CreateQueue(name.clone()),
                Intent::Command(QueueCommand::Rename { stamp, name }) => R::Rename {
                    stamp: *stamp,
                    name: name.clone(),
                },
                _ => return None,
            },
            Phase::Outcome => match job.draft? {
                PreparedDraft::Primitive(token) => R::Outcome(token),
                PreparedDraft::Action(token) => R::Action(w::actions::Request::Outcome(token)),
            },
            Phase::RetireDraft => match job.draft? {
                PreparedDraft::Primitive(token) => R::RetireDraft(token),
                PreparedDraft::Action(token) => R::Action(w::actions::Request::Retire(token)),
            },
            Phase::Destination => R::Summary(CollectionId::Queue(q.state?.selected_queue?)),
            Phase::Cursor => R::Cursor(stamp?),
            Phase::ValidateCursor => R::Ordinal {
                stamp: stamp?,
                track: job.old.as_ref()?.track,
            },
            Phase::VerifyIdentity => R::Summary(job.verification?.active.id),
            Phase::VerifySource => R::Checkpoint {
                stamp: job.destination?,
                cursor: Some(job.old.clone()?),
            },
            Phase::RefreshIdentity => R::Summary(job.read_recovery?.1.id),
            Phase::RefreshMember => R::Ordinal {
                stamp: stamp?,
                track: job.read_recovery?.2,
            },
            Phase::Ordinal => R::Ordinal {
                stamp: stamp?,
                track: match job.intent {
                    Intent::Command(QueueCommand::PlayMember { member, .. }) => member.track,
                    _ => job.cursor.as_ref()?.track,
                },
            },
            Phase::Pin => R::Pin(stamp?),
            Phase::Neighbor => R::Neighbor {
                stamp: stamp?,
                after: job.after,
                direction: match job.intent {
                    Intent::Skip(v) => v,
                    _ => Navigation::Next,
                },
            },
            Phase::Playing => R::RecordPlaying(q.active?),
            Phase::Checkpoint => R::Checkpoint {
                stamp: q.active?,
                cursor: job.old.clone(),
            },
            _ => return None,
        })
    }
    fn queue_after_retirement(&mut self) {
        self.queue_boundary_retired();
        self.queues.target = None;
        self.queues.successor = None;
        self.queues.candidate = None;
        self.queues.phase = if self.queues.pin.is_some() {
            Phase::Release
        } else {
            Phase::CommitState
        };
    }
    fn queue_retire_for_settings_apply(&mut self, target: SettingsRestart, operation: u64) {
        self.refresh_playback_snapshot();
        if !self.settings_apply_origin_matches(target) {
            self.queues.phase = Phase::Done;
            return;
        }
        let origin = target.origin();
        let shared = self.shared.clone();
        let fence = shared.commands.lock().unwrap_or_else(|e| e.into_inner());
        if shared.closing.load(Ordering::Acquire)
            || shared.latest_action.load(Ordering::Acquire) != origin.transport_action
        {
            self.queues.phase = Phase::Done;
            return;
        }
        let save = match target {
            SettingsRestart::Audio(_) => {
                let save = shared.metadata_save.lock().unwrap_or_else(|e| e.into_inner());
                if save.audio.is_some() {
                    self.queues.phase = Phase::Done;
                    return;
                }
                Some(save)
            }
            SettingsRestart::Equalizer(_) => {
                if shared.eq.lock().unwrap_or_else(|e| e.into_inner()).save_pending() {
                    self.queues.phase = Phase::Done;
                    return;
                }
                None
            }
        };
        let Ok(action) = shared.next_command_locked(&fence) else {
            self.fail(&format!("{} could not be applied: transport action sequence exhausted.", target.label()));
            self.queues.phase = Phase::Done;
            return;
        };
        let player = self.playback.as_mut().expect("Apply requires live output");
        match player.retire_playing_target(operation, origin.generation, origin.source_session) {
            Ok(stamp) => {
                shared.fence_settings_restart_boundary_locked(&fence);
                shared.latest_action.store(action, Ordering::Release);
                shared.eq_live_fence.invalidate();
                drop(save);
                drop(fence);
                self.action = action;
                self.view.transport_processed = action;
                self.view.queues.restored = false;
                let job = self.queues.job.as_mut().unwrap();
                job.action = action;
                job.retirement = Some(stamp);
                self.retire();
            }
            Err(error) => {
                if !matches!(error, DeviceControlError::StaleOutputIntent) {
                    self.fail(&error.to_string());
                }
                self.queues.phase = Phase::Done;
            }
        }
    }
    fn queue_finish_settings_apply_retirement(&mut self, receipt: TargetRetirement) -> bool {
        let job = self.queues.job.as_ref().unwrap();
        let Some(target) = job.settings_apply else { return true };
        let origin = target.origin();
        if receipt.retired_generation != origin.generation
            || !receipt.output_stop_acknowledged
            || !receipt.output_owner_joined
        {
            self.queue_audio_fail(&format!("{} could not be applied: the original output did not finish releasing.", target.label()));
            return false;
        }
        if job.action != self.shared.latest_action.load(Ordering::Acquire) {
            return true; // Keep the ordinary Resume checkpoint and supersession path.
        }
        let player = self.playback.as_ref().expect("Apply retirement belongs to its original facade");
        if let Some(terminal) = player.retired_terminal_boundary(receipt.stamp)
            && let (Some(stamp), Some(predecessor)) = (self.queues.active, self.queues.current)
            && job.old.as_ref().is_some_and(|cursor| cursor.track == predecessor.track)
        {
            let mode = match terminal.policy.mode() {
                1 => settings::RepeatMode::Queue,
                2 => settings::RepeatMode::One,
                _ => settings::RepeatMode::Off,
            };
            let job = self.queues.job.as_mut().unwrap();
            job.settings_apply = None;
            job.intent = Intent::TerminalFallback { stamp, predecessor, mode };
            job.reason = TransitionReason::AutomaticSuccessor;
            self.queue_continuation_transferred();
        } else if player.terminal_failure().is_some_and(|failure| {
            failure.generation == receipt.retired_generation
        }) {
            // Successful cleanup does not authorize recovery from a fault in
            // the retiring session. Checkpoint its cursor and retain the
            // original terminal failure for normal publication.
            let job = self.queues.job.as_mut().unwrap();
            job.intent = Intent::Checkpoint;
            job.failed = true;
            self.playback_intent = PlaybackIntent::Paused;
            self.queues.effective = DesiredState::Paused;
        } else if job.old.is_none() {
            self.queue_audio_fail(&format!("{} could not be applied: the final playback position is unavailable.", target.label()));
            return false;
        } else if receipt.source_session != origin.source_session {
            // A gapless successor crossed the output clock during shutdown.
            // Continue from its actual position with the previously applied
            // settings. The user's Apply was scoped to the departing track.
            self.queues.job.as_mut().unwrap().continue_with_active_settings();
        }
        true
    }
    fn queue_select_member(&mut self, member: CollectionMember) {
        let job = self.queues.job.as_mut().unwrap();
        job.member = Some(member);
        self.queues.phase = Phase::Pin;
    }
    /// Check the existing live cursor before a library revision can cause any
    /// destructive transport work. SQL authenticates membership/source facts;
    /// the original running lane and accepted EOF decisions retain ownership.
    fn queue_start_verification(&mut self) {
        // Reconcile the actual consumed identity before choosing a destructive
        // fallback. B may have consumed and ended since the cached A view.
        self.refresh_playback_snapshot();
        if self.retiring.is_some()
            || self.view.playback.as_ref().is_some_and(|playback| {
                matches!(playback.state, DeviceState::StoppingIO | DeviceState::Closing)
            })
        {
            // A library revision can arrive while an explicit Pause or Stop
            // still owns the departing output. Recheck its settled cursor
            // after retirement instead of admitting a new paused target.
            self.queues.library_dirty = true;
            return;
        }
        if self.queue_continuation_pending()
            && self
                .view
                .playback
                .as_ref()
                .and_then(|s| self.queue_terminal_boundary(s))
                .is_some()
        {
            self.queues.library_dirty = true;
            self.queue_restart_tick();
            return;
        }
        let captured = self.queues.active.and_then(|active| {
            // The owner reconciles this snapshot and selected_source together.
            // A newer facade snapshot may already describe a consumed successor
            // whose source projection has not reached this owner yet.
            let playback = self.view.playback.as_ref()?;
            if self.pending_seek.is_some()
                || self.source.is_some()
                || self.retiring.is_some()
                || !matches!(
                    playback.state,
                    DeviceState::Playing | DeviceState::Draining | DeviceState::Paused
                )
            {
                return None;
            }
            let cursor = self.queue_checkpoint_cursor(playback)?;
            Some((
                LiveVerification {
                    active,
                    target: self.queues.target,
                    generation: playback.generation,
                    source_session: playback.source_session,
                    track: cursor.track,
                },
                cursor,
            ))
        });
        if let Some((verification, cursor)) = captured {
            self.queue_start_job(self.action, Intent::Verify);
            let job = self.queues.job.as_mut().unwrap();
            job.verification = Some(verification);
            job.old = Some(cursor);
        } else {
            self.queue_start_job(self.action, Intent::Reconcile);
        }
    }
    fn queue_verification_current(&self) -> bool {
        let Some(job) = self.queues.job.as_ref() else {
            return false;
        };
        let Some(proof) = job.verification else {
            return false;
        };
        job.action == self.shared.latest_action.load(Ordering::Acquire)
            && !self.shared.closing.load(Ordering::Acquire)
            && self.pending_seek.is_none()
            && self.source.is_none()
            && self.retiring.is_none()
            && self.queues.active == Some(proof.active)
            && self.queues.target == proof.target
            && self
                .queues
                .state
                .and_then(|s| s.selected_queue)
                .map(CollectionId::Queue)
                == Some(proof.active.id)
            && self
                .selected_source
                .as_ref()
                .is_some_and(|s| s.0.anchor.id() == proof.track)
            && self.playback.as_ref().is_some_and(|p| {
                let s = p.snapshot();
                s.generation == proof.generation && s.source_session == proof.source_session
            })
    }
    fn queue_verification_retry(&mut self) {
        self.queues.library_dirty = true;
        self.queues.phase = Phase::Done;
    }
    fn queue_verification_reconcile(&mut self) {
        self.refresh_playback_snapshot();
        if self.queue_continuation_pending()
            && self
                .view
                .playback
                .as_ref()
                .and_then(|s| self.queue_terminal_boundary(s))
                .is_some()
        {
            // This exact original reply has been consumed. Hand the still-owned
            // terminal request to the existing fresh-stamp validation lane.
            self.queues.library_dirty = true;
            self.queues.phase = Phase::Done;
            return;
        }
        let job = self.queues.job.as_mut().unwrap();
        job.intent = Intent::Reconcile;
        job.verification = None;
        job.old = None;
        job.destination = None;
        self.queues.phase = Phase::State;
    }
    fn queue_response(&mut self, phase: Phase, result: Result<&S, &crate::worker::LibraryError>) {
        if matches!(phase, Phase::BoundaryState | Phase::BoundarySummary) {
            self.queue_boundary_response(phase, result);
            return;
        }
        if phase == Phase::Neighbor && self.queue_boundary_is_choice() {
            match result {
                Ok(S::Neighbor(step)) => self.queue_boundary_neighbor(step),
                _ => self.queue_boundary_choice_refused(),
            }
            return;
        }
        // Drain the original SQL reply before replacing speculation. No output
        // authority has transferred from a Successor job at these phases.
        if result.is_ok() && self.queue_successor_job_obsolete() {
            self.queues.phase = Phase::Done;
            return;
        }
        let response = match result {
            Ok(v) => v,
            Err(error)
                if phase == Phase::Commit
                    && self.queues.job.as_ref().is_some_and(|j| j.draft.is_some()) =>
            {
                self.queues.job.as_mut().unwrap().publication_error =
                    Some(bounded_error(&error.to_string()));
                self.queues.phase = Phase::Outcome;
                return;
            }
            Err(error) => {
                let collection_error = match error {
                    crate::worker::LibraryError::Io(error) => error
                        .get_ref()
                        .and_then(|e| e.downcast_ref::<crate::collections::CollectionError>())
                        .copied(),
                    _ => None,
                };
                if let Some(error) = collection_error
                    && self.queue_reject_switch(phase, error)
                {
                    return;
                }
                if phase == Phase::Playing
                    && collection_error == Some(crate::collections::CollectionError::Stale)
                    && !self.queues.shutting_down
                    && self.queues.active.is_some_and(|stamp| {
                        stamp.library_revision != self.library.database_generation()
                    })
                {
                    // A refused MRU write owns no change to the live stream.
                    // Verify its source before recording Playing with a fresh stamp.
                    self.queue_verification_retry();
                    return;
                }
                if collection_error == Some(crate::collections::CollectionError::Stale)
                    && matches!(phase, Phase::State | Phase::Neighbor)
                    && self.queues.job.as_ref().is_some_and(|job| matches!(job.intent, Intent::Successor))
                {
                    // This neighbor was only speculative. Use the current
                    // library stamp before trying it again. A refused read
                    // gives no reason to stop the live source.
                    self.queue_verification_retry();
                    return;
                }
                if phase == Phase::Checkpoint
                    && collection_error == Some(crate::collections::CollectionError::InvalidCursor)
                    && self.queues.job.as_ref().is_some_and(|job| {
                        job.terminal_probe && matches!(job.intent, Intent::TerminalFallback { .. })
                    })
                {
                    self.queue_lost_current("The consumed terminal source changed; no automatic successor was admitted or saved cursor replaced.");
                    return;
                }
                if phase == Phase::Checkpoint
                    && collection_error == Some(crate::collections::CollectionError::InvalidCursor)
                    && self
                        .queues
                        .job
                        .as_ref()
                        .is_some_and(|job| job.rejected_switch)
                {
                    self.queue_lost_current("The departing queue source changed; playback stopped without replacing the saved cursor.");
                    return;
                }
                if phase == Phase::Checkpoint
                    && collection_error == Some(crate::collections::CollectionError::InvalidCursor)
                    && self.queues.job.as_ref().is_some_and(|job| {
                        matches!(job.intent, Intent::Reconcile | Intent::Resume)
                    })
                {
                    self.queue_lost_current("The consumed queue source changed; playback stopped without replacing the saved cursor.");
                    return;
                }
                if phase == Phase::Checkpoint
                    && !self.queues.shutting_down
                    && (collection_error == Some(crate::collections::CollectionError::InvalidCursor)
                        || collection_error == Some(crate::collections::CollectionError::Stale)
                            && (self.queues.library_dirty
                                || self.queues.active.is_some_and(|stamp| {
                                    stamp.library_revision != self.library.database_generation()
                                })))
                    && self.queues.job.as_ref().is_some_and(|job| {
                        matches!(job.intent, Intent::Checkpoint)
                            && !job.rejected_switch
                            && job.settings_apply.is_none()
                    })
                {
                    if collection_error == Some(crate::collections::CollectionError::Stale) {
                        // A library revision invalidates this checkpoint,
                        // not the live source. Verify the current source
                        // against the fresh stamp before considering retirement.
                        self.queue_verification_retry();
                    } else {
                        self.queue_verification_reconcile();
                    }
                    return;
                }
                if matches!(phase, Phase::VerifyIdentity | Phase::VerifySource)
                    && let crate::worker::LibraryError::Io(error) = error
                    && let Some(error) = error
                        .get_ref()
                        .and_then(|e| e.downcast_ref::<crate::collections::CollectionError>())
                {
                    if !self.queue_verification_current()
                        || *error == crate::collections::CollectionError::Stale
                    {
                        self.queue_verification_retry();
                    } else {
                        self.queue_verification_reconcile();
                    }
                    return;
                }
                if matches!(phase, Phase::CatalogCount | Phase::CatalogScan)
                    && matches!(error, crate::worker::LibraryError::Io(e)
                        if e.get_ref().is_some_and(|e| e.is::<crate::collections::CollectionError>()))
                {
                    self.fail(
                        "Queue presentation changed; current membership must be revalidated.",
                    );
                    self.queues.catalog_dirty = true;
                    self.queues.job.as_mut().unwrap().failed = true;
                    self.queues.library_dirty = self
                        .queues
                        .active
                        .is_some_and(|s| s.library_revision != self.library.database_generation());
                    self.queues.phase = Phase::Done;
                    return;
                }
                let stale = matches!(error, crate::worker::LibraryError::Io(e)
                    if e.get_ref().and_then(|e| e.downcast_ref::<crate::collections::CollectionError>())
                        == Some(&crate::collections::CollectionError::Stale));
                if stale && self.queue_refresh_read(phase) {
                    return;
                }
                if matches!(phase, Phase::RefreshIdentity | Phase::RefreshMember)
                    && matches!(error, crate::worker::LibraryError::Io(e)
                        if e.get_ref().is_some_and(|e| e.is::<crate::collections::CollectionError>()))
                {
                    self.queue_lost_current(
                        "Queue identity could not be revalidated; playback stopped without replay.",
                    );
                    return;
                }
                let policy = matches!(error, crate::worker::LibraryError::Io(e)
                    if e.get_ref().is_some_and(|e| e.is::<crate::collections::CollectionError>()));
                if policy
                    && self.queues.job.as_ref().is_some_and(|job| {
                        matches!(job.intent, Intent::Command(QueueCommand::PlayMember { .. }))
                    })
                {
                    self.queue_lost_current("The captured Queue member changed during admission; playback stopped without selecting another member. Select the current row again.");
                    return;
                }
                let inactive = self
                    .queues
                    .job
                    .as_ref()
                    .is_some_and(|job| match job.intent {
                        Intent::Command(
                            QueueCommand::Create(_)
                            | QueueCommand::Rename { .. }
                            | QueueCommand::Refresh,
                        ) => true,
                        Intent::Command(
                            QueueCommand::Delete(stamp) | QueueCommand::Append { stamp, .. },
                        ) => {
                            self.queues
                                .state
                                .and_then(|state| state.selected_queue)
                                .map(CollectionId::Queue)
                                != Some(stamp.id)
                        }
                        _ => false,
                    });
                if policy && inactive {
                    self.fail(&format!("Queue edit was rejected: {error}"));
                    self.queues.job.as_mut().unwrap().failed = true;
                    self.queues.phase = Phase::Done;
                } else {
                    self.queue_fail(&format!("Queue persistence failed: {error}"));
                }
                return;
            }
        };
        match (phase, response) {
            (Phase::State | Phase::CommitState | Phase::Reload, S::State(state)) => {
                self.queues.state = Some(*state);
                self.view.queues.catalog_revision = Some(state.catalog_revision);
                self.view.queues.selected = state.selected_queue;
                if phase == Phase::Reload {
                    self.queues.phase = Phase::Catalog;
                    return;
                }
                if phase == Phase::CommitState
                    && let Intent::Command(QueueCommand::PlayMember { stamp, .. }) =
                        self.queues.job.as_ref().unwrap().intent
                    && state.selected_queue.map(CollectionId::Queue) != Some(stamp.id)
                {
                    self.queue_lost_current("The captured Queue is no longer selected; playback stopped without selecting another Queue.");
                    return;
                }
                if phase == Phase::CommitState
                    && self.queues.job.as_ref().unwrap().settings_apply.is_some()
                    && self.queues.active.map(|stamp| stamp.id)
                        != state.selected_queue.map(CollectionId::Queue)
                {
                    self.queue_lost_current("The active Queue changed before playback could restart.");
                    return;
                }
                let repeat = self.saved_playback_preferences().repeat_mode;
                let job = self.queues.job.as_mut().unwrap();
                self.queues.phase = if phase == Phase::CommitState {
                    if job.settings_apply.is_some()
                        && matches!(job.intent, Intent::Checkpoint)
                        && job.old.is_none()
                    {
                        Phase::Done
                    } else if job.rejected_switch
                        && (job.old.is_none()
                            || self.queues.active.map(|stamp| stamp.id)
                                != state.selected_queue.map(CollectionId::Queue))
                    {
                        job.catalog_only = true;
                        Phase::Catalog
                    } else if job.reconcile {
                        Phase::Destination
                    } else {
                        match job.intent {
                            Intent::Launch
                            | Intent::Reconcile
                            | Intent::Resume
                            | Intent::Automatic(_)
                            | Intent::TerminalFallback { .. }
                            | Intent::Skip(_)
                            | Intent::Checkpoint
                            | Intent::Command(QueueCommand::PlayMember { .. }) => {
                                if self.queues.shutting_down
                                    && (job.old.is_none()
                                        || self.queues.active.map(|s| s.id)
                                            != state.selected_queue.map(CollectionId::Queue))
                                {
                                    Phase::Done
                                } else {
                                    Phase::Destination
                                }
                            }
                            _ if job.draft.is_some() => Phase::Persist,
                            _ => Phase::Commit,
                        }
                    }
                } else {
                    match &job.intent {
                        Intent::Launch | Intent::Command(QueueCommand::Refresh) => Phase::Catalog,
                        Intent::Verify => Phase::VerifyIdentity,
                        Intent::Command(QueueCommand::Select(id)) => {
                            if state.selected_queue == Some(*id) {
                                // A transport no-op still owes a current catalog
                                // witness, including an authoritative live count.
                                job.catalog_only = true;
                                Phase::Catalog
                            } else {
                                Phase::Inspect
                            }
                        }
                        Intent::Command(QueueCommand::PlayRow(_)) => Phase::CleanBegin,
                        Intent::Command(QueueCommand::PlayMember { .. }) => Phase::Retire,
                        Intent::Command(QueueCommand::PreparedTemporary { token, .. }) => {
                            job.draft = Some(PreparedDraft::Primitive(*token));
                            if job.action != self.shared.latest_action.load(Ordering::Acquire) {
                                job.cancelled = true;
                                Phase::RetireDraft
                            } else {
                                Phase::Retire
                            }
                        }
                        Intent::Command(
                            command @ QueueCommand::PreparedAction {
                                prepared: action, ..
                            },
                        ) => {
                            job.draft = Some(PreparedDraft::Action(action.token));
                            job.inactive = command.prepared_creation()
                                || command.prepared_append().is_some_and(|stamp| {
                                    Some(stamp.id) != state.selected_queue.map(CollectionId::Queue)
                                });
                            if job.action != self.shared.latest_action.load(Ordering::Acquire) {
                                job.cancelled = true;
                                Phase::RetireDraft
                            } else if job.inactive {
                                Phase::Persist
                            } else {
                                Phase::Retire
                            }
                        }
                        Intent::Command(QueueCommand::Create(_) | QueueCommand::Rename { .. }) => {
                            Phase::Commit
                        }
                        Intent::Command(QueueCommand::PreparationStarted(_)) => Phase::Done,
                        Intent::Command(QueueCommand::PreparationRetired(_)) => Phase::Done,
                        Intent::Command(
                            QueueCommand::Delete(stamp) | QueueCommand::Append { stamp, .. },
                        ) => {
                            if Some(stamp.id) == state.selected_queue.map(CollectionId::Queue) {
                                Phase::Retire
                            } else {
                                Phase::Commit
                            }
                        }
                        Intent::Successor => {
                            job.destination = self.queues.active;
                            job.after = self
                                .queues
                                .current
                                .or(self.queues.candidate)
                                .map(|m| m.ordinal);
                            if repeat == settings::RepeatMode::One {
                                job.member = self.queues.current.or(self.queues.candidate);
                                Phase::Source
                            } else {
                                Phase::Neighbor
                            }
                        }
                        Intent::TerminalFallback { .. } if job.terminal_probe => Phase::Destination,
                        _ => Phase::Retire,
                    }
                };
            }
            (Phase::Catalog, S::Queues(rows)) => {
                self.view.queues.rows = rows
                    .rows()
                    .map(|v| QueueRow {
                        stamp: v.stamp(),
                        name: Arc::from(v.name()),
                        temporary: v.temporary(),
                        count: v.count(),
                        last_play_sequence: v.last_play_sequence(),
                    })
                    .collect::<Arc<[_]>>();
                let selected = self.view.queues.rows.iter().find(|r| {
                    matches!(r.stamp.id, CollectionId::Queue(id) if Some(id) == self.view.queues.selected)
                }).map(|row| (row.stamp, row.count));
                if selected.is_some_and(|(stamp, _)| {
                    stamp.library_revision != self.library.database_generation()
                }) {
                    self.queues.catalog_dirty = true;
                    self.queues.job.as_mut().unwrap().failed = true;
                    self.queues.phase = Phase::Done;
                    return;
                }
                self.queues.catalog_dirty = false;
                let job = self.queues.job.as_mut().unwrap();
                if job.presentation_refresh {
                    self.queues.phase = if let Some((stamp, count)) = selected {
                        self.queues.active = Some(stamp);
                        job.destination = Some(stamp);
                        if count.is_none() {
                            Phase::CatalogCount
                        } else {
                            Phase::Done
                        }
                    } else {
                        Phase::Done
                    };
                    return;
                }
                let next = if job.catalog_only
                    || matches!(
                        job.intent,
                        Intent::Command(QueueCommand::Refresh)
                            | Intent::Command(
                                QueueCommand::Create(_) | QueueCommand::Rename { .. }
                            )
                    ) {
                    Phase::Done
                } else if self.queues.state.unwrap().selected_queue.is_some() {
                    Phase::Destination
                } else {
                    self.queues.active = None;
                    self.view.queues.current = None;
                    self.view.queues.target = None;
                    self.view.playing = None;
                    Phase::Done
                };
                self.queues.phase = if let Some((stamp, None)) = selected {
                    job.destination = Some(stamp);
                    job.presentation_next = next;
                    Phase::CatalogCount
                } else {
                    next
                };
            }
            (Phase::CatalogCount, S::Scan(Some(token))) => {
                let job = self.queues.job.as_mut().unwrap();
                if Some(token.stamp()) != job.destination || token.rank_track().is_some() {
                    self.queue_fail("Queue recovery count identity does not match.");
                    return;
                }
                job.presentation_scan = Some(*token);
                self.queues.phase = Phase::CatalogScan;
            }
            (Phase::CatalogScan, S::ScanProgress { token, progress }) => {
                let job = self.queues.job.as_mut().unwrap();
                if Some(token.stamp()) != job.destination
                    || token.rank_track().is_some()
                    || progress.inspected > 128
                {
                    self.queue_fail("Queue recovery count identity does not match.");
                    return;
                }
                if token.stamp().library_revision != self.library.database_generation() {
                    self.queues.library_dirty = true;
                    self.queues.catalog_dirty = true;
                    job.failed = true;
                    self.queues.phase = Phase::Done;
                } else if progress.complete {
                    if let Some(row) = Arc::make_mut(&mut self.view.queues.rows)
                        .iter_mut()
                        .find(|r| r.stamp == token.stamp())
                    {
                        row.count = Some(progress.count);
                    }
                    self.queues.phase = job.presentation_next;
                } else {
                    job.presentation_scan = Some(*token);
                }
            }
            (Phase::Inspect, S::Summary(row)) => {
                self.queues.job.as_mut().unwrap().destination = Some(row.view().stamp());
                self.queues.phase = Phase::Retire;
            }
            (Phase::CleanBegin, S::Reclaimed(progress)) => {
                if progress.removed_members == 0 && !progress.removed_generation {
                    self.queues.phase = Phase::Begin;
                }
            }
            (Phase::Begin, S::Draft(token)) => {
                self.queues.job.as_mut().unwrap().draft = Some(PreparedDraft::Primitive(*token));
                self.queues.phase = Phase::Prepare;
            }
            (Phase::Prepare, S::Number(_)) => self.queues.phase = Phase::Seal,
            (Phase::Seal, S::Done) => self.queues.phase = Phase::Retire,
            (Phase::Release, S::Done) => {
                self.queues.pin = None;
                self.queues.phase = Phase::CommitState;
            }
            (Phase::Commit, _) => {
                let job = self.queues.job.as_mut().unwrap();
                job.committed = !matches!(
                    job.intent,
                    Intent::Command(
                        QueueCommand::Create(_)
                            | QueueCommand::Rename { .. }
                            | QueueCommand::Refresh
                    )
                );
                let inactive = job.inactive
                    || match job.intent {
                        Intent::Command(
                            QueueCommand::Delete(stamp) | QueueCommand::Append { stamp, .. },
                        ) => {
                            Some(stamp.id)
                                != self
                                    .queues
                                    .state
                                    .unwrap()
                                    .selected_queue
                                    .map(CollectionId::Queue)
                        }
                        _ => false,
                    };
                job.inactive = inactive;
                if !inactive
                    && matches!(
                        job.intent,
                        Intent::Command(QueueCommand::Select(_) | QueueCommand::Delete(_))
                    )
                    || !inactive && job.reason == TransitionReason::FreshStart
                {
                    self.selected_source = None;
                    self.queues.current = None;
                    self.view.queues.current = None;
                    self.view.queues.target = None;
                    self.view.playing = None;
                }
                self.queues.phase = if job.draft.is_some() {
                    Phase::RetireDraft
                } else if inactive {
                    Phase::Done
                } else {
                    Phase::Reload
                };
                if inactive {
                    self.queue_enqueue(Intent::Command(QueueCommand::Refresh));
                }
            }
            (
                Phase::Outcome,
                S::Outcome(outcome) | S::Action(w::actions::Response::Outcome(outcome)),
            ) => match outcome {
                crate::collections::SnapshotOutcome::Published(_)
                | crate::collections::SnapshotOutcome::Retired(Some(_)) => {
                    let job = self.queues.job.as_mut().unwrap();
                    job.committed = true;
                    if !job.inactive && job.reason == TransitionReason::FreshStart {
                        self.selected_source = None;
                        self.queues.current = None;
                        self.view.queues.current = None;
                        self.view.queues.target = None;
                        self.view.playing = None;
                    }
                    self.queues.phase = Phase::RetireDraft;
                }
                crate::collections::SnapshotOutcome::Preparing
                | crate::collections::SnapshotOutcome::Sealed
                | crate::collections::SnapshotOutcome::Retired(None) => {
                    self.queues.job.as_mut().unwrap().cancelled = true;
                    self.queues.phase = Phase::RetireDraft;
                }
                crate::collections::SnapshotOutcome::NotRetained => self
                    .queue_fail("Queue publication outcome is unresolved; no action was replayed."),
            },
            (Phase::Recover, S::Outcome(outcome)) => {
                if matches!(outcome, crate::collections::SnapshotOutcome::NotRetained) {
                    self.queue_fail("Recovered queue outcome is no longer retained; record preserved and no action replayed.");
                    return;
                }
                if let Err(error) = self.queue_clear_journal() {
                    self.queue_fail(&error.to_string());
                    return;
                }
                let desired = self.queue_launch_state();
                self.queues.effective = desired;
                let job = self.queues.job.as_mut().unwrap();
                job.intent = Intent::Launch;
                job.reason = TransitionReason::LaunchRestore;
                job.desired = desired;
                self.queues.phase = Phase::State;
            }
            (
                Phase::RetireDraft,
                S::Outcome(outcome) | S::Action(w::actions::Response::Outcome(outcome)),
            ) => {
                if !matches!(
                    outcome,
                    crate::collections::SnapshotOutcome::Published(_)
                        | crate::collections::SnapshotOutcome::Retired(_)
                ) {
                    self.queue_fail("Queue draft retirement has no terminal acknowledgment; original receipt retained and no action replayed.");
                    return;
                }
                // The matching worker response acknowledges both terminal SQL
                // disposition and token/pin release. Receipt cleanup is separate.
                let job = self.queues.job.as_mut().unwrap();
                if job.preparation && job.external {
                    job.terminal_candidate = Some(*outcome);
                }
                job.draft = None;
                if let Err(error) = self.queue_clear_journal() {
                    self.queue_fail(&error.to_string());
                    return;
                }
                let job = self.queues.job.as_mut().unwrap();
                if job.cancelled
                    && self.queues.control_action.is_some_and(|(action, state)| {
                        action > job.action && state == DesiredState::Stopped
                    })
                    && let Some(cursor) = &mut job.old
                {
                    cursor.consumed_frames = 0;
                }
                self.queues.phase = if job.cancelled {
                    if job.old.is_some() && self.queues.active.is_some() {
                        job.intent = Intent::Checkpoint;
                        Phase::Checkpoint
                    } else {
                        Phase::Done
                    }
                } else if job.inactive {
                    self.queue_enqueue(Intent::Command(QueueCommand::Refresh));
                    Phase::Done
                } else {
                    Phase::Reload
                };
            }
            (Phase::Destination, S::Summary(row)) => {
                let stamp = row.view().stamp();
                if let Intent::TerminalFallback {
                    stamp: expected, ..
                } = self.queues.job.as_ref().unwrap().intent
                {
                    if (stamp.id, stamp.generation, stamp.revision)
                        != (expected.id, expected.generation, expected.revision)
                        || self
                            .queues
                            .state
                            .and_then(|s| s.selected_queue)
                            .map(CollectionId::Queue)
                            != Some(expected.id)
                    {
                        self.queue_lost_current("Terminal Queue authority changed; no automatic successor was admitted.");
                        return;
                    }
                }
                if self.queues.job.as_ref().unwrap().terminal_probe {
                    // A compatible library currency renewal is not cancellation.
                    // Authenticate the original consumed member/cursor at the
                    // fresh full stamp before resolving any next member.
                    if stamp.library_revision != self.library.database_generation() {
                        return;
                    }
                    let old = self
                        .view
                        .playback
                        .as_ref()
                        .and_then(|s| self.queue_cursor_at(s.position_frames));
                    if old.is_none() {
                        self.queue_lost_current("The consumed terminal source could not be revalidated; no automatic successor was admitted.");
                        return;
                    }
                    let job = self.queues.job.as_mut().unwrap();
                    job.destination = Some(stamp);
                    job.old = old;
                    self.queues.active = Some(stamp);
                    // The transactional Checkpoint authenticates membership and
                    // the complete consumed-source witness before next-member
                    // resolution; a separate discarded ordinal adds no proof.
                    self.queues.phase = Phase::Checkpoint;
                    return;
                }
                if let Intent::Command(QueueCommand::PlayMember {
                    stamp: expected,
                    member,
                }) = self.queues.job.as_ref().unwrap().intent
                {
                    if stamp != expected
                        || stamp.library_revision != self.library.database_generation()
                        || self
                            .queues
                            .state
                            .and_then(|state| state.selected_queue)
                            .map(CollectionId::Queue)
                            != Some(expected.id)
                    {
                        self.queue_lost_current("The captured Queue membership changed; playback stopped without choosing another member.");
                        return;
                    }
                    let job = self.queues.job.as_mut().unwrap();
                    job.destination = Some(stamp);
                    job.member = Some(member);
                    job.cursor = None;
                    self.queues.active = Some(stamp);
                    self.queues.phase = if job.old.is_some() {
                        Phase::Checkpoint
                    } else {
                        Phase::Ordinal
                    };
                    return;
                }
                let job = self.queues.job.as_mut().unwrap();
                job.destination = Some(stamp);
                self.queues.active = Some(stamp);
                self.queues.phase = if job.rejected_switch
                    || job.settings_apply.is_some() && matches!(job.intent, Intent::Checkpoint)
                {
                    Phase::ValidateCursor
                } else if self.queues.shutting_down
                    || (job.old.is_some() && job.reconcile)
                    || (job.old.is_some()
                        && (matches!(
                            job.intent,
                            Intent::Reconcile
                                | Intent::Resume
                                | Intent::Automatic(_)
                                | Intent::TerminalFallback { .. }
                                | Intent::Skip(_)
                                | Intent::Command(QueueCommand::Append { .. })
                        ) || matches!(&job.intent, Intent::Command(c) if c.prepared_append().is_some())))
                {
                    if matches!(job.intent, Intent::Reconcile | Intent::Resume) {
                        Phase::ValidateCursor
                    } else {
                        Phase::Checkpoint
                    }
                } else if let Some(phase) = terminal_resolution(job) {
                    phase
                } else if let Intent::Automatic(member) = job.intent {
                    job.member = Some(member);
                    job.cursor = None;
                    Phase::Pin
                } else if job.reason == TransitionReason::FreshStart
                    && matches!(
                        job.intent,
                        Intent::Command(
                            QueueCommand::PlayRow(_)
                                | QueueCommand::PreparedTemporary { .. }
                                | QueueCommand::PreparedAction { .. }
                        )
                    )
                {
                    Phase::Neighbor
                } else {
                    Phase::Cursor
                };
            }
            (Phase::Cursor, S::Cursor(cursor)) => {
                if cursor.is_none()
                    && matches!(self.queues.job.as_ref().unwrap().intent, Intent::Reconcile)
                    && self.queues.job.as_ref().unwrap().old.is_none()
                {
                    self.queue_lost_current("The current queue source is no longer available; playback stopped. Play explicitly to choose a remaining member.");
                    return;
                }
                let repeat = self.saved_playback_preferences().repeat_mode;
                let job = self.queues.job.as_mut().unwrap();
                job.cursor = cursor.clone();
                // A reconcile after append/repeat carries the retired control origin.
                if matches!(
                    job.intent,
                    Intent::Reconcile
                        | Intent::Resume
                        | Intent::Skip(_)
                        | Intent::Checkpoint
                        | Intent::Command(QueueCommand::Append { .. })
                ) || job.reconcile
                    || matches!(&job.intent, Intent::Command(c) if c.prepared_append().is_some())
                {
                    job.cursor = job.old.clone().or(job.cursor.take());
                }
                if job.reset_position
                    && let Some(cursor) = &mut job.cursor
                {
                    cursor.consumed_frames = 0;
                }
                // Only the exact player's Ended acknowledgment under this
                // original explicit Play authorizes a restart. Saved/estimated
                // totals and a near-end Pause are not exhaustion evidence.
                if matches!(job.intent, Intent::Resume) && job.restart_exhausted {
                    job.after = None;
                    job.wrapped = false;
                    if repeat == settings::RepeatMode::Queue {
                        job.cursor = None;
                    } else if let Some(cursor) = &mut job.cursor {
                        cursor.consumed_frames = 0;
                    }
                }
                self.queues.phase = if job.cursor.is_some() {
                    Phase::Ordinal
                } else {
                    Phase::Neighbor
                };
            }
            (Phase::Ordinal, S::OptionalNumber(ordinal)) => {
                if let Intent::Command(QueueCommand::PlayMember { member, .. }) =
                    self.queues.job.as_ref().unwrap().intent
                {
                    if *ordinal == Some(member.ordinal) {
                        self.queue_select_member(member);
                    } else {
                        self.queue_lost_current("The captured Queue member is no longer available at its original position; playback stopped without choosing another member.");
                    }
                    return;
                }
                let job = self.queues.job.as_mut().unwrap();
                if let Some(ordinal) = ordinal {
                    if matches!(job.intent, Intent::Skip(_)) {
                        job.after = Some(*ordinal);
                        job.cursor = None;
                        self.queues.phase = Phase::Neighbor;
                    } else {
                        let track = job.cursor.as_ref().unwrap().track;
                        self.queue_select_member(CollectionMember {
                            track,
                            ordinal: *ordinal,
                        });
                    }
                } else {
                    if matches!(job.intent, Intent::Resume | Intent::Reconcile) {
                        self.queue_lost_current("The original queue member is no longer available; playback stopped without selecting another member.");
                        return;
                    }
                    job.cursor = None;
                    self.queues.phase = Phase::Neighbor;
                }
            }
            (Phase::VerifyIdentity, S::Summary(row)) => {
                let fresh = row.view().stamp();
                let expected = self
                    .queues
                    .job
                    .as_ref()
                    .unwrap()
                    .verification
                    .unwrap()
                    .active;
                if self
                    .queues
                    .state
                    .and_then(|s| s.selected_queue)
                    .map(CollectionId::Queue)
                    != Some(expected.id)
                {
                    self.queue_verification_reconcile();
                } else if !self.queue_verification_current() {
                    self.queue_verification_retry();
                } else if (fresh.id, fresh.generation, fresh.revision)
                    != (expected.id, expected.generation, expected.revision)
                {
                    self.queue_verification_reconcile();
                } else if fresh.library_revision != self.library.database_generation() {
                    self.queue_verification_retry();
                } else {
                    self.queues.job.as_mut().unwrap().destination = Some(fresh);
                    self.queues.phase = Phase::VerifySource;
                }
            }
            (Phase::VerifySource, S::Done) => {
                let fresh = self.queues.job.as_ref().unwrap().destination.unwrap();
                if !self.queue_verification_current()
                    || fresh.library_revision != self.library.database_generation()
                {
                    self.queue_verification_retry();
                } else {
                    self.queues.active = Some(fresh);
                    self.queues.library_dirty = false;
                    self.queues.checkpoint_at = Instant::now();
                    self.queues.job.as_mut().unwrap().catalog_only = true;
                    self.queues.phase = Phase::Reload;
                }
            }
            (Phase::ValidateCursor, S::OptionalNumber(Some(_))) => {
                self.queues.phase = Phase::Checkpoint;
            }
            (Phase::ValidateCursor, S::OptionalNumber(None)) => {
                let job = self.queues.job.as_mut().unwrap();
                if matches!(job.intent, Intent::Resume)
                    && job.action == self.shared.latest_action.load(Ordering::Acquire)
                    && self.queues.library_dirty
                {
                    // The newer explicit Play owns a fresh selection after
                    // SQL verified loss of the retiring member. A reconcile
                    // by itself cannot select a successor.
                    job.old = None;
                    job.reason = TransitionReason::FreshStart;
                    job.restart_exhausted = false;
                    self.queues.phase = Phase::Cursor;
                } else {
                    self.queue_lost_current("The consumed queue member lost library membership; playback stopped without selecting another member.");
                }
            }
            (Phase::RefreshIdentity, S::Summary(row)) => {
                let fresh = row.view().stamp();
                let expected = self.queues.job.as_ref().unwrap().read_recovery.unwrap().1;
                if (fresh.id, fresh.generation, fresh.revision)
                    != (expected.id, expected.generation, expected.revision)
                {
                    self.queue_lost_current("Queue membership changed during admission; playback stopped without replay.");
                } else {
                    self.queues.active = Some(fresh);
                    self.queues.job.as_mut().unwrap().destination = Some(fresh);
                    self.queues.phase = Phase::RefreshMember;
                }
            }
            (Phase::RefreshMember, S::OptionalNumber(Some(_))) => {
                self.queues.phase = self
                    .queues
                    .job
                    .as_mut()
                    .unwrap()
                    .read_recovery
                    .take()
                    .unwrap()
                    .0;
            }
            (Phase::RefreshMember, S::OptionalNumber(None)) => {
                self.queue_lost_current("The original queue target disappeared during admission; playback stopped without selecting another member.");
            }
            (Phase::Pin, S::Pin(pin)) => {
                self.queues.pin = Some(*pin);
                self.queues.phase = Phase::Source;
            }
            (Phase::Neighbor, S::Neighbor(step)) => {
                if self.queue_boundary_is_choice() {
                    self.queue_boundary_neighbor(step);
                    return;
                }
                if let Some(member) = step.member {
                    if matches!(self.queues.job.as_ref().unwrap().intent, Intent::Successor) {
                        self.queues.job.as_mut().unwrap().member = Some(member);
                        self.queues.phase = Phase::Source;
                    } else if self.queues.job.as_ref().unwrap().terminal_probe {
                        let job = self.queues.job.as_mut().unwrap();
                        job.member = Some(member);
                        job.terminal_probe = false;
                        self.queues.phase = Phase::Retire;
                    } else {
                        self.queue_select_member(member);
                    }
                } else if let Some(after) = step.next_after {
                    self.queues.job.as_mut().unwrap().after = Some(after);
                } else {
                    let repeat = match self.queues.job.as_ref().unwrap().intent {
                        Intent::TerminalFallback { mode, .. } => mode,
                        _ => self.saved_playback_preferences().repeat_mode,
                    };
                    let job = self.queues.job.as_mut().unwrap();
                    if !job.wrapped && job.after.is_some() && repeat == settings::RepeatMode::Queue
                    {
                        job.wrapped = true;
                        job.after = None;
                    } else if matches!(job.intent, Intent::Successor) {
                        self.queue_continuation_no_next();
                        // Enabled sessions retain logical exhaustion. Physical
                        // Finish/PolicyDrain, once accepted, stays irreversible.
                        if let Some(player) = &self.playback
                            && let Err(error) = player.queue_successor(None, 0, 0)
                        {
                            self.fail(&error.to_string());
                        }
                        self.queues.phase = Phase::Done;
                    } else if matches!(job.intent, Intent::TerminalFallback { .. }) {
                        self.queue_continuation_exhausted();
                    } else {
                        self.view.queues.target = None;
                        self.view.queues.current = None;
                        self.queues.current = None;
                        self.selected_source = None;
                        self.view.playing = None;
                        self.queues.phase = Phase::Done;
                    }
                }
            }
            (Phase::Playing, S::Done) => {
                self.queues.recorded = self.queues.active.and_then(|stamp| match stamp.id {
                    CollectionId::Queue(id) => {
                        self.view.playback.as_ref().map(|s| (id, s.generation))
                    }
                    _ => None,
                });
                self.queues.job.as_mut().unwrap().catalog_only = true;
                self.queues.phase = Phase::Reload;
            }
            (Phase::Checkpoint, S::Done) => {
                let job = self.queues.job.as_mut().unwrap();
                if job.checkpoint_resets_position()
                    && let Some(cursor) = &mut job.old
                    && cursor.consumed_frames != 0
                {
                    // Stop arrived after the previous checkpoint dispatch.
                    // Preserve the acknowledged write, then commit the newer
                    // explicit reset exactly once.
                    cursor.consumed_frames = 0;
                    self.queues.phase = Phase::Checkpoint;
                    return;
                }
                self.queues.checkpoint_at = Instant::now();
                self.queues.checkpoint_observation = job.checkpoint_observation;
                if job.terminal_probe {
                    self.queues.library_dirty = false;
                }
                self.queues.phase = if matches!(job.intent, Intent::Checkpoint) {
                    Phase::Done
                } else if matches!(job.intent, Intent::Command(QueueCommand::PlayMember { .. })) {
                    job.cursor = None;
                    Phase::Ordinal
                } else if let Some(phase) = terminal_resolution(job) {
                    if job.terminal_probe && job.member.is_some() {
                        job.terminal_probe = false;
                        self.queues.phase = Phase::Retire;
                        return;
                    }
                    phase
                } else if let Intent::Automatic(member) = job.intent {
                    job.member = Some(member);
                    job.cursor = None;
                    Phase::Pin
                } else {
                    Phase::Cursor
                };
            }
            _ => self.queue_fail("Unexpected queue persistence response; playback stopped."),
        }
    }
    /// Current standalone route. Composition replaces this wrapper with its
    /// one poll, calls queue_consume_collection_reply, drops Reply, and then
    /// calls queue_advance. Never invoke both polling routes in one owner.
    #[cfg(test)]
    pub(super) fn queue_tick(&mut self) {
        self.collection_tick();
    }
    pub(super) fn queue_collection_waiting(&self) -> bool {
        self.queues.waiting.is_some()
    }
    pub(super) fn queue_preparation_ticket(&self) -> Option<QueueTicket> {
        self.queues.preparing
    }
    pub(super) fn queue_unknown_collection_reply(&mut self) {
        self.queue_fail("Unowned collection reply; mutation outcome is unresolved.");
    }
    /// Borrow the unique reply only for a matching request. False leaves it
    /// wholly owned by the central router; this method never polls or drops it.
    pub(super) fn queue_consume_collection_reply(&mut self, reply: &w::Reply) -> bool {
        let Some((request, phase)) = self.queues.waiting else {
            return false;
        };
        if request != reply.request_id() {
            return false;
        }
        self.queues.waiting = None;
        // A halted queue can retire its ordinary job before an already
        // admitted SQL reply arrives. The router still owns that reply, but
        // there is no longer a job to advance with its result.
        if !self.queues.halted || self.queues.job.is_some() {
            self.queue_response(phase, reply.result());
        }
        true
    }
    /// The router may dispatch the first capture only after the begin marker
    /// has reached this state and its preceding queue Reply has been dropped.
    pub(super) fn queue_preparation_ready(&self, ticket: QueueTicket) -> bool {
        self.queues.preparing == Some(ticket)
            && self.queues.initialized
            && !self.queues.halted
            && !self.queues.shutting_down
            && self.view.library_failure.is_none()
            && !self.shared.closing.load(Ordering::Acquire)
            && self.queues.phase == Phase::Idle
            && self.queues.waiting.is_none()
            && self.queues.job.is_none()
    }
    /// Loaded/durable policy only. Parent uses this same Arc when registering a
    /// task; unsaved repeat drafts never reach render or a speculative descriptor.
    pub(super) fn queue_repeat_policy(
        &mut self,
    ) -> io::Result<Arc<crate::playback::typed_transport::boundary::Policy>> {
        if let Some(policy) = &self.queues.repeat_policy {
            return Ok(policy.clone());
        }
        let saved = self.saved_playback_preferences();
        let policy = Arc::new(
            crate::playback::typed_transport::boundary::Policy::new(
                saved.revision,
                repeat_code(saved.repeat_mode),
            )
            .map_err(|e| io::Error::other(format!("Repeat policy admission: {e:?}")))?,
        );
        self.queues.repeat_policy = Some(policy.clone());
        Ok(policy)
    }
    fn queue_policy_save_precheck(
        &mut self,
        expected: u64,
        draft: settings::PlaybackPreferences,
    ) -> io::Result<()> {
        let previous = self.saved_playback_preferences();
        if previous.revision != expected {
            return Err(io::Error::other(
                "Saved playback preferences changed; reload before saving",
            ));
        }
        let candidate = draft.saved_after(previous)?;
        self.queue_repeat_policy()?
            .prepare(candidate.revision, repeat_code(candidate.repeat_mode))
            .map_err(|e| io::Error::other(format!("Repeat policy capacity before save: {e:?}")))?;
        Ok(())
    }
    fn queue_publish_saved_policy(
        &mut self,
        candidate: settings::PlaybackPreferences,
    ) -> io::Result<()> {
        let policy = self.queue_repeat_policy()?;
        let publication = policy
            .prepare(candidate.revision, repeat_code(candidate.repeat_mode))
            .map_err(|e| io::Error::other(format!("Durable repeat policy validation: {e:?}")))?;
        let session = (policy.load().mode() != repeat_code(candidate.repeat_mode))
            .then(|| self.playback.as_ref().and_then(|p| p.boundary_handle()))
            .flatten()
            .filter(|s| s.enabled());
        let guard = session
            .as_ref()
            .map(|s| s.gate.begin_policy_publication())
            .transpose()
            .map_err(|e| io::Error::other(format!("Durable repeat boundary publication: {e:?}")))?;
        policy
            .publish(publication)
            .map_err(|e| io::Error::other(format!("Durable repeat policy publication: {e:?}")))?;
        if let Some(guard) = guard {
            guard.finish().map_err(|e| {
                io::Error::other(format!("Durable repeat boundary completion: {e:?}"))
            })?;
        }
        Ok(())
    }
    fn queue_preferences_saved(&mut self, result: settings_writer::PlaybackPreferenceSaveResult) {
        self.view.queues.preference_pending = false;
        self.view.queues.preference_readback_request =
            matches!(result.outcome, settings::ConfirmedSave::Uncertain(_))
                .then_some(result.request_id);
        let mut published = matches!(result.outcome, settings::ConfirmedSave::Durable);
        if published {
            // Publication/revocation precedes public preference success/ACK.
            // Same-repeat/autoplay-only saves advance currency without revoking.
            if let Err(error) = self.queue_publish_saved_policy(result.candidate) {
                published = false;
                self.view.queues.persistence_error = Some(bounded_error(&format!(
                    "Playback preferences are durable, but runtime policy publication failed: {error}"
                )));
                self.fail(&error.to_string());
                self.queues.halted = true;
            }
            self.view.queues.preferences = result.candidate;
        }
        if let Some(action) = self.queues.preference_action.take() {
            self.queue_acknowledge(QueueAcknowledgment {
                ticket: QueueTicket(action),
                operation: 0,
                outcome: if published {
                    QueueOutcome::Completed
                } else {
                    QueueOutcome::Failed
                },
            });
        }
        match result.outcome {
            settings::ConfirmedSave::Durable => {
                self.view.queues.preferences = result.candidate;
            }
            settings::ConfirmedSave::Rejected(error)
            | settings::ConfirmedSave::Uncertain(error) => {
                self.view.queues.persistence_error = Some(bounded_error(&format!(
                    "Playback preferences request {}: {error}",
                    result.request_id
                )));
            }
        }
    }
    pub(super) fn queue_advance(&mut self) {
        if let Some(receipt) = self
            .view
            .queues
            .terminal_receipt
            .as_ref()
            .filter(|r| r.0.requested.load(Ordering::Acquire))
            .cloned()
        {
            let mut pending = self
                .shared
                .queue_preparation
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if *pending == Some(receipt.ticket()) {
                *pending = None;
                receipt.0.consumed.store(true, Ordering::Release);
                self.view.queues.terminal_receipt = None;
            }
        }
        if let Some(result) = self.take_playback_preferences_save_result() {
            self.queue_preferences_saved(result);
        }
        // Publish an already completed durable mode save before any original
        // SQL registration completion can activate its older captured policy.
        if self.queue_boundary_progress() {
            return;
        }
        if self.queues.halted || self.view.library_failure.is_some() {
            let error = self
                .view
                .queues
                .persistence_error
                .clone()
                .unwrap_or_else(|| {
                    bounded_error("Queue authority terminated before preparation job start.")
                });
            self.queue_retain_failed_preparation(&error, false);
            return;
        }
        if self.queues.waiting.is_some() {
            return;
        }
        if self.queue_successor_job_obsolete() {
            self.queues.phase = Phase::Done;
        }
        // A processed newer control already cancelled this source preparation.
        // Its obsolete result may never arrive, so it cannot fence completion.
        // The initial target retirement/pin release has finished at these phases;
        // drafts and committed publication retain their separate outcome path.
        if matches!(self.queues.phase, Phase::Source | Phase::Admit)
            && self.queues.job.as_ref().is_some_and(|job| {
                !job.committed
                    && job.draft.is_none()
                    && matches!(job.intent, Intent::Resume | Intent::Reconcile | Intent::TerminalFallback { .. })
                    && job.action != self.shared.latest_action.load(Ordering::Acquire)
                    && self.action == self.shared.latest_action.load(Ordering::Acquire)
            })
        {
            self.queues.prepared = None;
            self.source = None;
            self.queues.job.as_mut().unwrap().cancelled = true;
            self.queues.phase = Phase::Done;
        }
        // SQL publication/selection owns its outcome even after supersession.
        // Reconcile the committed context under the latest processed control;
        // never leave the departing source attributed to the selected queue.
        let latest = self.shared.latest_action.load(Ordering::Acquire);
        // A launch has no publication to replay, but its canceled source result
        // may never arrive. Rebind its pre-target reads to the processed control
        // and resolve a current preparation. Once a target exists, the ordinary
        // Target/Seek cancellation route owns it and must retain newer seeks.
        let launch = self.queues.target.is_none()
            && self.queues.job.as_ref().is_some_and(|job| matches!(job.intent, Intent::Launch));
        if !self.queues.shutting_down
            && self.queues.job.as_ref()
                .is_some_and(|job| (job.committed || launch) && !job.inactive && job.action != latest)
            && matches!(
                self.queues.phase,
                Phase::Reload
                    | Phase::Catalog
                    | Phase::Destination
                    | Phase::Cursor
                    | Phase::Ordinal
                    | Phase::Pin
                    | Phase::Source
                    | Phase::Admit
                    | Phase::Target
                    | Phase::Playing
                    | Phase::Checkpoint
            )
        {
            if self.action != latest {
                return;
            }
            let phase = self.queues.phase;
            let replacement = self.queues.preparing == Some(QueueTicket(latest))
                || self.queues.commands.iter().chain(self.queues.completion.iter()).any(|(action, _, intent)| {
                    *action == latest && matches!(intent, Intent::Command(QueueCommand::PlayRow(_) | QueueCommand::PlayMember { .. } | QueueCommand::PreparedTemporary { .. }))
                    || *action == latest && matches!(intent, Intent::Command(c) if c.prepared_intent().is_some_and(|i| i.destination == PreparedDestination::Temporary))
                });
            if launch {
                // Only superseded internal Play intents can leave the head
                // without execution. Never overtake a Select, edit or receipt.
                while self.queues.commands.front().is_some_and(|(action, ticket, intent)| {
                    *action != latest && ticket.0 == 0 && matches!(intent, Intent::Resume)
                }) {
                    self.queues.commands.pop_front();
                }
            }
            let launch_play = if !replacement && launch
                && self.playback_intent == PlaybackIntent::Playing
            {
                self.queues.commands.front().filter(|(action, ticket, intent)| {
                    *action == latest && ticket.0 == 0 && matches!(intent, Intent::Resume)
                }).map(|_| 0)
            } else {
                None
            };
            if launch && !replacement && launch_play.is_none()
                && self.queues.effective == DesiredState::Playing
                && self.queues.commands.iter().any(|(action, ticket, intent)| {
                    *action == latest && ticket.0 == 0 && matches!(intent, Intent::Resume)
                })
            {
                // This Play is deferred behind FIFO work such as Select.
                // Keep launch and that work silent until the original Resume
                // reaches dispatch; saved autoplay must not start them first.
                self.queues.effective = DesiredState::Paused;
            }
            if let Some(index) = launch_play {
                // Move this internal Play into the launch continuation. It has
                // no independent Queue receipt; retaining it would execute a
                // second Resume and retire the output this same Play starts.
                self.queues.commands.remove(index);
            }
            let job = self.queues.job.as_mut().unwrap();
            job.cancelled = !launch || replacement;
            job.action = latest;
            job.desired = if replacement {
                DesiredState::Paused
            } else if launch_play.is_some() {
                DesiredState::Playing
            } else {
                self.queues.effective
            };
            job.reason = if launch { TransitionReason::LaunchRestore } else { TransitionReason::QueueRestore };
            job.reset_position |=
                self.queues.control_action == Some((latest, DesiredState::Stopped))
                    || launch && self.queues.launch_reset_position;
            if job.reset_position
                && let Some(cursor) = &mut job.cursor
            {
                cursor.consumed_frames = 0;
            }
            if phase == Phase::Target {
                // A newer control may already apply to an admitted destination.
                // Retire that actual task before restoring its logical position.
                job.reconcile = true;
                job.retirement = None;
                job.old = None;
                self.queues.phase = Phase::Retire;
            } else if matches!(phase, Phase::Source | Phase::Admit) {
                self.queues.prepared = None;
                self.source = None;
                self.queues.phase = Phase::Source;
            }
        }
        if self.queues.shutting_down
            && !self.queues.close_rebased
            && let Some(job) = self.queues.job.as_mut()
        {
            if job.draft.is_some() {
                self.queues.phase = Phase::RetireDraft;
            } else {
                if self.queues.phase != Phase::Retire
                    && self.queues.target.is_some_and(|target| target.operation == job.operation)
                {
                    // This job admitted a new target after any earlier
                    // retirement. Close needs the new target's own receipt.
                    job.retirement = None;
                }
                if job.verification.take().is_some() || self.queues.target.is_some() {
                    // A prior departing cursor cannot checkpoint a newly admitted
                    // destination. Final close takes the actual target's receipt.
                    // A live proof is provisional. Final close must take its
                    // source/frame from the acknowledged retirement below.
                    job.old = None;
                }
                job.intent = Intent::Checkpoint;
                job.settings_apply = None;
                self.queues.phase = Phase::Retire;
                self.queues.close_rebased = true;
            }
        }
        if self.queues.phase == Phase::Done {
            let exceptional = self.queues.job.as_ref().is_some_and(|job| {
                job.preparation
                    && job.external
                    && (job.failed || job.cancelled)
                    && job.terminal_candidate.is_some()
            });
            if exceptional
                && self
                    .view
                    .queues
                    .terminal_receipt
                    .as_ref()
                    .is_some_and(|r| !r.consumed())
            {
                self.queue_fail(
                    "An unconsumed original preparation terminal receipt is still retained.",
                );
                return;
            }
            let job = self.queues.job.take().unwrap();
            if exceptional {
                self.view.queues.terminal_receipt = Some(QueuePreparationTerminalReceipt(
                    Arc::new(PreparationTerminalInner {
                        owner: Arc::downgrade(&self.shared),
                        ticket: job.ticket,
                        outcome: job
                            .terminal_candidate
                            .expect("exceptional receipt candidate"),
                        requested: std::sync::atomic::AtomicBool::new(false),
                        consumed: std::sync::atomic::AtomicBool::new(false),
                    }),
                ));
            }
            let mut pending = self
                .shared
                .queue_preparation
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if *pending == Some(job.ticket) && !exceptional {
                *pending = None;
            }
            drop(pending);
            self.view.queues.completed = job.operation;
            if job.external {
                self.queue_acknowledge(QueueAcknowledgment {
                    ticket: job.ticket,
                    operation: job.operation,
                    outcome: if job.failed {
                        QueueOutcome::Failed
                    } else if job.cancelled {
                        QueueOutcome::Superseded
                    } else {
                        QueueOutcome::Completed
                    },
                });
            }
            self.view.queues.busy = false;
            self.queues.phase = Phase::Idle;
        }
        if self.queues.phase == Phase::Idle {
            if self.queues.shutting_down {
                return;
            }
            if let Some((action, ticket, intent)) = self.queues.completion.take() {
                self.queue_start_ticketed_job(action, ticket, intent);
            } else if self
                .queues
                .preparing
                .is_some_and(|ticket| self.queue_preparation_ready(ticket))
            {
                return;
            }
        }
        if self.queues.phase == Phase::Idle {
            // A joined natural boundary owns the next transport decision.
            // Give it the idle lane before a catalog refresh can reconcile the
            // departing member at its already-consumed end position.
            self.queue_restart_tick();
            if !self.queues.initialized {
                self.queues.initialized = true;
                self.view.queues.preferences = self.saved_playback_preferences();
                match self.queue_read_journal() {
                    Ok(Some(bytes)) => {
                        let receipt = serde_json::from_slice::<RecoveryRecord>(&bytes)
                            .map_err(io::Error::other)
                            .and_then(|r| r.receipt(&self.paths));
                        match receipt {
                            Ok(receipt) => {
                                self.queues.journal = Some(bytes);
                                self.queue_start_job(self.action, Intent::Recover(receipt));
                                self.queues.phase = Phase::Recover;
                            }
                            Err(error) => {
                                self.queue_fail(&error.to_string());
                                return;
                            }
                        }
                    }
                    Ok(None) => self.queue_start_job(self.action, Intent::Launch),
                    Err(error) => {
                        self.queue_fail(&error.to_string());
                        return;
                    }
                }
            } else if !self.queues.commands.is_empty() {
                // At most ACTION_CAPACITY unstarted commands can be retired in
                // this turn. Start only one real job, without making the latest
                // row wait another owner turn for each obsolete bare row.
                while self.queues.phase == Phase::Idle && !self.queues.halted {
                    let Some((action, ticket, intent)) = self.queues.commands.pop_front() else {
                        break;
                    };
                    self.queue_start_ticketed_job(action, ticket, intent);
                }
            } else if self.queues.library_dirty {
                self.queues.library_dirty = false;
                if self
                    .queues
                    .active
                    .is_some_and(|s| s.library_revision != self.library.database_generation())
                {
                    self.queue_start_verification();
                } else if self.queues.catalog_dirty {
                    self.queue_start_catalog_refresh();
                }
            } else if self.queues.catalog_dirty {
                self.queue_start_catalog_refresh();
            } else if let Some(snapshot) = self.view.playback.as_ref() {
                let identity = self.queues.active.and_then(|stamp| match stamp.id {
                    CollectionId::Queue(id) => Some((id, snapshot.generation)),
                    _ => None,
                });
                if snapshot.state == DeviceState::Playing
                    && self.queues.recorded != identity
                    && identity.is_some()
                {
                    self.queue_start_job(self.action, Intent::Checkpoint);
                    self.queues.phase = Phase::Playing;
                } else if self.queues.active.is_some()
                    && (self.queues.checkpoint_at.elapsed() >= Duration::from_secs(5)
                        || self.queues.checkpoint_due)
                    && (matches!(snapshot.state, DeviceState::Playing | DeviceState::Draining)
                        || (snapshot.output_stop_acknowledged && snapshot.worker_completed))
                {
                    let observation = self.queue_checkpoint_observation(snapshot);
                    if !self.queues.checkpoint_due
                        && observation.is_some()
                        && observation == self.queues.checkpoint_observation
                    {
                        // No cursor allocation or SQL request for an unchanged
                        // timed observation. Explicit and close checkpoints
                        // still take their original authority/acknowledgments.
                        self.queues.checkpoint_at = Instant::now();
                    } else if let Some(cursor) = self.queue_checkpoint_cursor(snapshot) {
                        self.queue_start_job(self.action, Intent::Checkpoint);
                        let job = self.queues.job.as_mut().unwrap();
                        job.old = Some(cursor);
                        job.checkpoint_observation = observation;
                        self.queues.phase = Phase::Checkpoint;
                    }
                } else if self.playback.as_ref().is_some_and(|p| p.needs_successor())
                    && self.playback_intent == PlaybackIntent::Playing
                    && !self.queue_boundary_unresolved_candidate()
                    && self.successor.is_none()
                    && self.successor_projection.is_none()
                    && self.queues.target.is_some()
                    && self.queues.active.is_some()
                {
                    self.queue_start_job(self.action, Intent::Successor);
                }
            }
        }
        match self.queues.phase {
            Phase::Persist => {
                if self.queues.job.as_ref().unwrap().action
                    != self.shared.latest_action.load(Ordering::Acquire)
                {
                    self.queues.job.as_mut().unwrap().cancelled = true;
                    self.queues.phase = Phase::RetireDraft;
                } else {
                    match self.queue_write_journal() {
                        Ok(()) => self.queues.phase = Phase::Commit,
                        Err(error) => {
                            let text =
                                format!("Queue recovery record could not be persisted: {error}");
                            if self.queues.job.as_ref().unwrap().preparation {
                                // Publish has not been admitted. Retire the
                                // transferred draft once, preserving any prior
                                // or partial journal bytes. Done alone releases
                                // the reservation after the worker acknowledges.
                                let job = self.queues.job.as_mut().unwrap();
                                job.failed = true;
                                job.cancelled = true;
                                job.publication_error = Some(bounded_error(&text));
                                self.view.queues.persistence_error = Some(bounded_error(&text));
                                self.fail(&text);
                                self.queues.phase = Phase::RetireDraft;
                            } else {
                                self.queue_fail(&text);
                            }
                            return;
                        }
                    }
                }
            }
            Phase::Retire => {
                if self.queues.job.as_ref().unwrap().retirement.is_none() {
                    if matches!(self.queues.job.as_ref().unwrap().intent, Intent::Skip(_)) {
                        if self.retiring.is_some() {
                            return;
                        }
                        if self.output_teardown_unavailable() {
                            let error = self.view.error.clone().unwrap();
                            self.queue_audio_fail(&error);
                            return;
                        }
                    }
                    let job = self.queues.job.as_ref().unwrap();
                    if let Some(target) = job.settings_apply {
                        self.queue_retire_for_settings_apply(target, job.operation);
                    } else {
                        // Resume was queued asynchronously. Recheck before the
                        // first output/seek/processing mutation, including recovery
                        // from device loss with a nonzero final consumed cursor.
                        if job.reason == TransitionReason::Resume
                            && !job.reset_position
                            && let Some(player) = &self.playback
                            && player.snapshot().state != DeviceState::Ended
                            && let Err(error) = player.check_resume()
                        {
                            self.fail(&error.to_string());
                            self.queues.job.as_mut().unwrap().failed = true;
                            self.queues.phase = Phase::Done;
                            return;
                        }
                        let operation = job.operation;
                        self.view.queues.restored = false;
                        // Pending application seeks have not been accepted by the
                        // facade. Retirement cancels them; only its control_origin
                        // can preserve an accepted positional request.
                        self.retire();
                        if let Some(player) = &mut self.playback {
                            let generation = player.snapshot().generation;
                            match player.retire_target(operation, generation) {
                                Ok(stamp) => self.queues.job.as_mut().unwrap().retirement = Some(stamp),
                                Err(e) => self.queue_fail(&e.to_string()),
                            }
                        } else {
                            self.queue_after_retirement();
                        }
                    }
                }
                if let Some(stamp) = self.queues.job.as_ref().and_then(|j| j.retirement)
                    && let Some(receipt) = self
                        .playback
                        .as_ref()
                        .and_then(|p| p.retirement_status(stamp))
                {
                    self.view.queues.last_retirement = Some(receipt);
                    if !receipt.reusable
                        || !receipt.io_completed
                        || receipt.notification_error.is_some()
                    {
                        self.queue_fail("Queue output retirement failed; no database transition or restore was admitted.");
                        return;
                    }
                    let job = self.queues.job.as_ref().unwrap();
                    let current_apply = job.settings_apply.is_some()
                        && job.action == self.shared.latest_action.load(Ordering::Acquire);
                    let cursor = self.queue_retired_cursor(receipt, !current_apply);
                    if self.queues.job.as_ref().unwrap().old.is_none() {
                        self.queues.job.as_mut().unwrap().old = cursor;
                    }
                    if self.queue_finish_settings_apply_retirement(receipt) {
                        self.queue_after_retirement();
                    }
                }
            }
            Phase::Source => {
                let Some(member) = self.queues.job.as_ref().unwrap().member else {
                    self.queues.phase = Phase::Done;
                    return;
                };
                let request = self.next_request();
                if matches!(self.queues.job.as_ref().unwrap().intent, Intent::Successor) {
                    self.queues.successor = Some(member);
                    self.successor = Some(PendingSuccessor {
                        action: self.queues.job.as_ref().unwrap().action,
                        epoch: self.epoch,
                        request,
                        track: Some(member.track),
                        retry: true,
                    });
                    self.queues.successor_repeat_mode =
                        Some(self.view.queues.preferences.repeat_mode);
                    self.queues.phase = Phase::Done;
                } else {
                    self.resolve(member.track);
                    self.queues.phase = Phase::Admit;
                }
            }
            Phase::Admit => {
                if let Some(prepared) = self.queues.prepared.take() {
                    self.queue_admit(prepared);
                }
            }
            Phase::Target => {
                if self.queues.job.as_ref().unwrap().action
                    != self.shared.latest_action.load(Ordering::Acquire)
                {
                    self.queues.job.as_mut().unwrap().cancelled = true;
                    if !self.queues.job.as_ref().unwrap().committed {
                        self.queues.phase = Phase::Done;
                    }
                    return;
                }
                if let (Some(target), Some(player)) = (self.queues.target, &self.playback) {
                    if self.queues.boundary.enabled
                        && player.target_prepared(target)
                        && !player.boundary_handle().is_some_and(|s| s.enabled())
                        && self.playback_intent == PlaybackIntent::Playing
                    {
                        self.queue_boundary_start_initial();
                        return;
                    }
                    match player.target_status(target) {
                        TargetStatus::Pending => (),
                        TargetStatus::Ready { desired, .. } => {
                            self.view.queues.restored = true;
                            self.view.queues.position_provenance =
                                Some(if self.queues.current.is_some() {
                                    PositionProvenance::Consumed
                                } else {
                                    PositionProvenance::Validated
                                });
                            self.queues.phase = if desired == DesiredState::Playing {
                                Phase::Playing
                            } else {
                                Phase::Done
                            };
                        }
                        TargetStatus::Ended { frame } => {
                            let job = self.queues.job.as_mut().unwrap();
                            if matches!(job.intent, Intent::Resume)
                                && job.settings_apply.is_none()
                                && job.desired == DesiredState::Playing
                                && !job.restart_exhausted
                                && frame > 0
                                && job
                                    .cursor
                                    .as_ref()
                                    .is_some_and(|cursor| cursor.consumed_frames == frame)
                            {
                                // One bounded fresh admission, retaining the
                                // original action/operation and all stale guards.
                                // First retire/join this actual EOF target and
                                // checkpoint its real position; never replay Play.
                                job.restart_exhausted = true;
                                job.retirement = None;
                                job.old = None;
                                self.queues.phase = Phase::Retire;
                            } else {
                                self.view.queues.restored = true;
                                self.queues.phase = Phase::Done;
                            }
                        }
                        status @ (TargetStatus::Failed(_) | TargetStatus::Superseded) => {
                            let detail = format!(
                                "Queue target admission failed ({status:?}); restored playback was not acknowledged."
                            );
                            self.queue_audio_fail(&detail);
                        }
                    }
                }
            }
            _ => (),
        }
        if self.queues.phase == Phase::Commit
            && self.queues.job.as_ref().is_some_and(|job| {
                job.draft.is_some()
                    && job.action != self.shared.latest_action.load(Ordering::Acquire)
            })
        {
            self.queues.job.as_mut().unwrap().cancelled = true;
            self.queues.phase = Phase::RetireDraft;
        }
        if self.queues.phase == Phase::Checkpoint
            && let Some(job) = self.queues.job.as_mut()
            && job.checkpoint_resets_position()
            && let Some(cursor) = &mut job.old
        {
            cursor.consumed_frames = 0;
        }
        if self.collection_queue_dispatch_allowed()
            && let Some(request) = self.queue_request()
        {
            let shared = self.shared.clone();
            let publication_fence = if self.queues.phase == Phase::Commit {
                Some(shared.commands.lock().unwrap_or_else(|e| e.into_inner()))
            } else {
                None
            };
            if self.queues.phase == Phase::Commit
                && self.queues.job.as_ref().is_some_and(|job| {
                    job.draft.is_some()
                        && job.action != shared.latest_action.load(Ordering::Acquire)
                })
            {
                self.queues.job.as_mut().unwrap().cancelled = true;
                self.queues.phase = Phase::RetireDraft;
                return;
            }
            let id = self.next_request();
            match self.library.try_collection(id, request, Default::default()) {
                Ok(()) => {
                    // Only this admitted write consumes pending work. Its later
                    // acknowledgment must not clear a newer request.
                    if self.queues.phase == Phase::Checkpoint {
                        self.queues.checkpoint_due = self.queues.job.as_ref().unwrap()
                            .checkpoint_requested_during_job;
                    }
                    self.queues.waiting = Some((id, self.queues.phase));
                }
                Err(Admission::QueueFull | Admission::PageBudgetExhausted) => (),
                Err(e) => self.queue_fail(&format!("Queue request was not admitted: {e:?}")),
            }
            drop(publication_fence);
        }
        self.view.queues.current = self.queues.current;
    }
    /// A matching source lookup/submit failure has no preparation result left
    /// to arrive. Finish the existing queue job through its original terminal
    /// receipt; waiting in Admit would retain the frontend Driver forever.
    pub(super) fn queue_source_failed(&mut self, message: &str) -> bool {
        if self.queues.phase != Phase::Admit || self.queues.job.is_none() {
            return false;
        }
        self.queue_audio_fail(message);
        true
    }
    pub(super) fn queue_prepared(&mut self, prepared: Prepared) {
        if self.queues.phase == Phase::Admit && prepared.epoch == self.epoch {
            self.queues.prepared = Some(prepared);
        }
    }
    pub(super) fn queue_needs_seek_qualification(&self,source:&LibrarySource)->bool {
        let frame=self.queues.job.as_ref().and_then(|j|j.cursor.as_ref()).map_or(0,|c|c.consumed_frames);
        self.queues.phase==Phase::Admit&&frame!=0
            &&source.technical.stream.backend!=crate::metadata::technical::Backend::Symphonia
            &&self.playback.as_ref().is_none_or(|p|p.check_source_target(source,frame).is_err())
    }
    fn queue_admit(&mut self, prepared: Prepared) {
        let Some(job) = self.queues.job.as_ref() else {
            return;
        };
        if prepared.epoch != self.epoch
            || prepared.revision != self.library.database_generation()
            || job
                .destination
                .or(self.queues.active)
                .is_some_and(|stamp| stamp.library_revision != self.library.database_generation())
        {
            if prepared.epoch == self.epoch && self.queue_refresh_read(Phase::Admit) {
                return;
            }
            self.queue_audio_fail(
                "Queue destination changed during preparation; restore was not completed.",
            );
            return;
        }
        // Newer transport actions can retire a prepared operation without audio.
        if job.action != self.shared.latest_action.load(Ordering::Acquire) {
            let committed = job.committed;
            self.queues.job.as_mut().unwrap().cancelled = true;
            self.queues.phase = if committed {
                Phase::Source
            } else {
                Phase::Done
            };
            self.source = None;
            return;
        }
        let (source, format, pin, labels) = match prepared.result {
            Ok(v) => v,
            Err(e) => {
                self.queue_audio_fail(e);
                return;
            }
        };
        if let Some(cursor) = &job.cursor
            && (cursor.track != source.anchor.id()
                || cursor.object_key != source.path_key
                || cursor.file_bytes != source.file_bytes
                || cursor.modified_ns != source.modified_ns
                || cursor.stream_fingerprint
                    != source.technical.stream.fingerprint().unwrap_or_default()
                || cursor.sample_rate != source.sample_rate
                || cursor.channels != source.channels)
        {
            self.queue_audio_fail(
                "Saved queue source observation changed; restore was not completed.",
            );
            return;
        }
        let operation = job.operation;
        let reason = job.reason;
        let desired = job.desired;
        let frame = job.cursor.as_ref().map_or(0, |c| c.consumed_frames);
        // A restored nonzero optional cursor needs a current original-worker
        // capability or matching retained readiness. SQL duration/codec alone
        // cannot grant it. Refuse before changing settings, processing intent,
        // source selection or output ownership.
        let position_admission = if let Some(player) = &self.playback {
            player.check_source_target_qualified(&source, frame,labels.seek.as_ref())
        } else if labels.seek.as_ref().is_some_and(|q|self.audio_engine.handle().probe().accepts_seek(q,&source.technical)) {
            Ok(())
        } else if frame != 0 && source.technical.stream.backend != crate::metadata::technical::Backend::Symphonia {
            Err(DeviceControlError::SeekUnavailable)
        } else {
            Ok(())
        };
        if let Err(error) = position_admission {
            if job.settings_apply.is_some() {
                self.queue_audio_fail(&error.to_string());
            } else {
                self.fail(&error.to_string());
                self.queues.job.as_mut().unwrap().failed = true;
                self.queues.phase = Phase::Done;
                self.source = None;
            }
            return;
        }
        if self.playback.is_none() {
            let request = OpenRequest {
                mode: self.view.requested_mode,
                endpoint: EndpointPolicy::Default,
                exclusive_format: None,
            };
            #[cfg(any(test, feature = "application-integration-controls"))]
            let created = self.playback_factory.as_ref().map_or_else(
                || DevicePlayback::new_for_application(self.audio_engine.handle(), request.clone()),
                |factory| factory(self.audio_engine.handle(), request.clone()),
            );
            #[cfg(not(any(test, feature = "application-integration-controls")))]
            let created = DevicePlayback::new_for_application(self.audio_engine.handle(), request);
            match created {
                Ok(player) => {
                    if let Err(error) = player
                        .install_session_construction_gate(self.eq_session_construction_gate())
                    {
                        self.queue_audio_fail(&format!(
                            "Session construction admission setup failed: {error:?}"
                        ));
                        return;
                    }
                    if let Err(e) = player.enable_eq_lifecycle() {
                        self.queue_audio_fail(&e.to_string());
                        return;
                    }
                    self.playback = Some(player);
                }
                Err(e) => {
                    self.queue_audio_fail(&e.to_string());
                    return;
                }
            }
        }
        // Factory creation can outlive the library worker. A prepared source
        // must still have access to its original authority before output admission.
        if self.library_playback_unavailable() {
            return;
        }
        let job = self.queues.job.as_ref().unwrap();
        let shared = self.shared.clone();
        let fence = shared.commands.lock().unwrap_or_else(|e| e.into_inner());
        if shared.closing.load(Ordering::Acquire)
            || shared.latest_action.load(Ordering::Acquire) != job.action
        {
            let committed = job.committed;
            self.queues.job.as_mut().unwrap().cancelled = true;
            self.queues.phase = if committed { Phase::Source } else { Phase::Done };
            self.source = None;
            return;
        }
        let apply = job.settings_apply;
        // EQ edits share the command fence. Audio saves use a separate
        // reservation, which must remain stable through target admission.
        let audio_save = matches!(apply, Some(SettingsRestart::Audio(_))).then(|| {
            shared.metadata_save.lock().unwrap_or_else(|e| e.into_inner())
        });
        let apply_audio = matches!(apply, Some(SettingsRestart::Audio(target))
            if target.revision == self.view.audio.session.saved().revision
                && self.view.audio.save_state == AudioSaveState::Committed
                && audio_save.as_ref().is_some_and(|save| save.audio.is_none()));
        let apply_eq = matches!(apply, Some(SettingsRestart::Equalizer(target))
            if self.deferred_eq_revision() == Some(target.revision)
                && !shared.eq.lock().unwrap_or_else(|e| e.into_inner()).save_pending());
        let reason = if apply.is_some() && !apply_audio && !apply_eq {
            let job = self.queues.job.as_mut().unwrap();
            job.continue_with_active_settings();
            job.reason
        } else {
            reason
        };
        let fresh = matches!(
            reason,
            TransitionReason::FreshStart
                | TransitionReason::Resume
                | TransitionReason::ManualSkip
                | TransitionReason::LaunchRestore
        );
        let fresh_processing = apply_eq || (fresh && reason != TransitionReason::Resume);
        // A save that superseded this restart leaves both the new revision
        // and the previous processing/output configuration with their owners.
        let capture = if apply_audio || (apply.is_none() && fresh) {
            match self.view.audio.session.begin_explicit() {
                Ok(capture) => Some(capture),
                Err(error) => {
                    drop(audio_save);
                    drop(fence);
                    self.queue_audio_fail(&error.to_string());
                    return;
                }
            }
        } else {
            None
        };
        let settings = capture
            .map(|c| c.settings())
            .or_else(|| self.view.audio.session.automatic_next())
            .or_else(|| self.audio_capture.map(|(_, c)| c.settings()))
            .unwrap_or(self.view.audio.session.saved());
        let setup = match if fresh_processing {
            self.eq_explicit_startup_setup()
        } else {
            self.eq_continuity_startup_setup()
        } {
            Ok(v) => v,
            Err(e) => {
                drop(audio_save);
                drop(fence);
                self.queue_audio_fail(&e.to_string());
                return;
            }
        };
        // Existing setup capture also handles the source-independent passthrough
        // credential. TargetProcessing itself contains no destination gain facts.
        let player = self.playback.as_mut().unwrap();
        let captured = setup.map_or(Ok(()), |s| s.capture(player));
        if let Err(e) = captured {
            self.eq_startup_control_failed(setup);
            drop(audio_save);
            drop(fence);
            self.queue_audio_fail(&e.to_string());
            return;
        }
        let processing = setup.map_or(
            ProcessingCapture {
                settings,
                output: None,
                dsp: None,
                requires_initial_float: false,
            },
            |setup| setup.processing_capture(settings),
        );
        player.enable_continuous();
        if self.queues.boundary.enabled
            && let Err(error) = player.require_boundary_registration()
        {
            self.eq_startup_control_failed(setup);
            drop(audio_save);
            drop(fence);
            self.queue_audio_fail(&error.to_string());
            return;
        }
        let admitted = self.library.admit_playback(|| {
            player.set_gain(self.view.gain)?;
            player.admit_target_qualified(
                &source,
                TargetRequest {
                    operation,
                    frame,
                    desired,
                    membership_revision: prepared.revision,
                    query_revision: self.view.query_generation,
                    reason: if apply_eq { TransitionReason::ApplyEqualizer } else { reason },
                    processing: if fresh_processing {
                        TargetProcessing::Fresh(processing)
                    } else {
                        TargetProcessing::Retained(processing)
                    },
                },
                labels.seek.as_ref(),
            )
        });
        drop(audio_save);
        drop(fence);
        match admitted {
            Ok(Ok(stamp)) => {
                if matches!(self.queues.job.as_ref().unwrap().intent, Intent::Launch) {
                    self.queues.launch_reset_position = false;
                }
                self.eq_startup_admitted(setup, stamp.generation);
                self.bind_playback_operation(stamp.generation);
                self.audio_capture = capture.map(|c| (stamp.generation, c));
                self.queues.target = Some(stamp);
                self.queues.candidate = self.queues.job.as_ref().unwrap().member;
                self.queues.current = None;
                self.view.queues.current = None;
                self.view.queues.target = Some(source.anchor.id());
                self.view.queues.restored = false;
                self.view.playing = Some(source.anchor.id());
                self.view.playing_title = labels.title;
                self.view.playing_artist = labels.artist;
                self.selected_source = Some((source, format, pin));
                if let (Some(member), Some(stamp)) = (self.queues.candidate, self.queues.active) {
                    let action = self.queues.job.as_ref().unwrap().action;
                    self.queue_tuple_restart_admitted(
                        member,
                        stamp,
                        self.queues.target.unwrap(),
                        action,
                        reason == TransitionReason::AutomaticSuccessor,
                    );
                }
                self.artwork_committed();
                self.source = None;
                self.playback_intent = if desired == DesiredState::Playing {
                    PlaybackIntent::Playing
                } else {
                    PlaybackIntent::Paused
                };
                self.queues.phase = Phase::Target;
            }
            Ok(Err(e)) => {
                self.eq_startup_control_failed(setup);
                self.queue_audio_fail(&e.to_string());
            }
            Err(_) => {
                self.eq_startup_control_failed(setup);
                self.queue_fail("Library authority terminated before queue admission.");
            }
        }
    }
    pub(super) fn queue_checkpoint_later(&mut self) {
        self.queues.checkpoint_due = true;
        if let Some(job) = self.queues.job.as_mut() {
            // A cursor may already have been captured even before dispatch.
            // Conservatively retain this request for the following job.
            job.checkpoint_requested_during_job = true;
        }
    }
    fn queue_successor_job_obsolete(&self) -> bool {
        // Read-only speculation belongs to its original transport action.
        // Drain any accepted reply, then retire it before touching a player
        // that a newer Pause/Stop/replacement may already have changed.
        self.queues.job.as_ref().is_some_and(|job| {
            matches!(job.intent, Intent::Successor)
                && (job.repeat_mode != self.view.queues.preferences.repeat_mode
                    || job.action != self.shared.latest_action.load(Ordering::Acquire)
                    || self.playback_intent != PlaybackIntent::Playing
                    || self.shared.closing.load(Ordering::Acquire))
        })
    }
    pub(super) fn queue_successor_policy_current(&self) -> bool {
        self.successor.is_none()
            || self
                .queues
                .successor_repeat_mode
                .is_none_or(|mode| mode == self.view.queues.preferences.repeat_mode)
    }
    pub(super) fn queue_discard_successor_speculation(&mut self) {
        // Only called after the original unsent/result owner is discharged.
        // An accepted Next/Finish and its projection are never recalled.
        self.successor = None;
        self.queues.successor = None;
        self.queues.successor_repeat_mode = None;
    }
    /// Keep the SQL owner alive until the final audio retirement and checkpoint
    /// have acknowledged their own outcomes. Never replay an in-flight mutation.
    pub(super) fn queue_shutdown_checkpoint(&mut self) {
        self.retire_queue_display();
        if self
            .view
            .queues
            .terminal_receipt
            .as_ref()
            .is_some_and(|r| !r.consumed())
        {
            self.fail_shutdown(
                "Queue preparation",
                "The original terminal receipt has not been consumed.",
            );
        }
        self.queues.shutting_down = true;
        self.queues.commands.clear();
        if !self.queues.halted && self.queues.job.is_none() {
            self.queue_retain_failed_preparation(
                "Transferred queue preparation did not reach its job before final close; original receipt retained.",
                true,
            );
            if self.view.queues.preparation_cleanup_error.is_some() {
                self.queues.halted = true;
            }
        }
        if self.queues.halted {
            let error = self
                .view
                .queues
                .persistence_error
                .clone()
                .unwrap_or_else(|| {
                    bounded_error("Queue authority terminated before preparation job start.")
                });
            self.queue_retain_failed_preparation(&error, true);
            if let Some(error) = self.view.queues.preparation_cleanup_error.clone() {
                self.fail_shutdown("Queue preparation", &error);
            }
            return;
        }
        if self.queues.job.is_none() && self.queues.active.is_none() {
            return;
        }
        if self.queues.job.is_none() {
            self.queue_start_job(self.action, Intent::Checkpoint);
        }
        self.view.state = ApplicationState::Closing;
        while self.queues.job.is_some() || self.queues.waiting.is_some() {
            if let Some(error) = self.library.try_terminal() {
                self.library_terminated(error);
                self.queue_fail("Library terminated during the final queue checkpoint; no restore success was recorded.");
            }
            self.refresh_playback_snapshot();
            self.eq_tick();
            self.collection_tick();
            if self.queues.halted {
                self.fail_shutdown(
                    "Queue checkpoint",
                    "Persistence or audio retirement failed; no restore success was recorded.",
                );
                break;
            }
            self.publish();
            thread::sleep(Duration::from_millis(2));
        }
    }
    pub(super) fn queue_tuple_restart_original_operation(
        &self,
        action: u64,
        operation: Option<u64>,
        stamp: CollectionStamp,
        member: CollectionMember,
    ) -> bool {
        self.queues.job.as_ref().is_some_and(|j|j.action==action && Some(j.operation)==operation && !j.cancelled && !j.failed
            && j.desired==DesiredState::Playing && matches!(j.intent,Intent::TerminalFallback{stamp:s,predecessor,..}
                if predecessor==member && (s.id,s.generation,s.revision)==(stamp.id,stamp.generation,stamp.revision)))
    }
    pub(super) fn queue_tuple_restart_retirement_matches(
        &self,
        operation: Option<u64>,
        snapshot: &DeviceSnapshot,
        proof: crate::playback::device::CompletedTupleChange,
    ) -> bool {
        let Some(job) = self.queues.job.as_ref().filter(|j| {
            Some(j.operation) == operation && j.action == self.action && !j.cancelled && !j.failed
        }) else {
            return false;
        };
        let Some(stamp) = job
            .retirement
            .filter(|s| s.operation == job.operation && s.generation == snapshot.generation)
        else {
            return false;
        };
        self.playback
            .as_ref()
            .and_then(|p| p.retirement_status(stamp))
            .is_some_and(|r| {
                r.retired_generation == proof.boundary.identity.output_epoch
                    && r.source_session == proof.boundary.identity.source_generation
                    && snapshot.source_session == r.source_session
                    && r.consumed_identity == Some(proof.boundary.identity)
                    && r.consumed_frame == Some(proof.cursor.source_frame)
                    && r.output_stop_acknowledged
                    && r.io_completed
                    && r.output_owner_joined
                    && r.reusable
                    && r.notification_error.is_none()
            })
    }
    pub(super) fn queue_automatic_restart_pending(
        &self,
        action: u64,
        operation: Option<u64>,
    ) -> bool {
        self.queues.job.as_ref().is_some_and(|j| {
            j.action == action
                && !j.cancelled
                && !j.failed
                && j.desired == DesiredState::Playing
                && (operation == Some(j.operation)
                    && j.reason == TransitionReason::AutomaticSuccessor
                    || matches!(
                        j.intent,
                        Intent::TerminalFallback { .. } | Intent::Automatic(_)
                    ))
        }) || self.queues.commands.iter().any(|(a, _, i)| {
            *a == action && matches!(i, Intent::TerminalFallback { .. } | Intent::Automatic(_))
        })
    }
    pub(super) fn queue_restart_successor(&mut self, original_action: u64) {
        // A newer explicit command can update self.action before it retires
        // the old epoch. A completed drain still belongs to its original action.
        if original_action != self.action
            || original_action != self.shared.latest_action.load(Ordering::Acquire)
        {
            self.queue_discard_successor_speculation();
            return;
        }
        if let Some(member) = self.queues.successor {
            self.queue_enqueue(Intent::Automatic(member));
        }
        self.successor = None;
    }
    pub(super) fn queue_restart_tick(&mut self) {
        if self.queues.job.is_none()
            && self.queues.commands.is_empty()
            && !self.queue_boundary_unresolved_candidate()
            && self.successor.is_none()
            && self.successor_projection.is_none()
            && self.pending_seek.is_none()
            && self.source.is_none()
            && self.retiring.is_none()
            && self.action == self.shared.latest_action.load(Ordering::Acquire)
            && self.playback_intent == PlaybackIntent::Playing
            && !self.shared.closing.load(Ordering::Acquire)
            && !self.queues.halted
            && !self.queues.shutting_down
            && self.view.library_failure.is_none()
            && let Some(receipt) = self
                .view
                .playback
                .as_ref()
                .and_then(|s| self.queue_terminal_boundary(s))
            && self.queues.terminal_boundary_used != Some(receipt.retirement.retired_generation)
            && self
                .queues
                .target
                .is_some_and(|t| t.generation == receipt.retirement.retired_generation)
            && let (Some(stamp), Some(predecessor)) = (self.queues.active, self.queues.current)
            && self
                .selected_source
                .as_ref()
                .is_some_and(|(s, _, _)| s.anchor.id() == predecessor.track)
        {
            // At most one ordinary re-admission after real output/source cleanup.
            // A later settings save cannot revise this already frozen boundary.
            let mode = match receipt.policy.mode() {
                1 => settings::RepeatMode::Queue,
                2 => settings::RepeatMode::One,
                _ => settings::RepeatMode::Off,
            };
            let forced = self.queue_boundary_forced_fallback();
            if !self.queue_continuation_ended()
                && (mode != settings::RepeatMode::Off
                    || forced
                    || self.queue_continuation_needs_resolution())
            {
                if self.queue_enqueue(Intent::TerminalFallback {
                    stamp,
                    predecessor,
                    mode,
                }) {
                    self.queues.terminal_boundary_used =
                        Some(receipt.retirement.retired_generation);
                    self.queue_continuation_transferred();
                }
            }
        }
        if !self.queues.boundary.enabled
            && self
                .playback
                .as_ref()
                .is_some_and(|p| p.handoff_interruption().is_some())
            && self
                .successor_projection
                .as_ref()
                .is_some_and(|p| p.epoch == self.epoch && p.action == self.action)
            && self.action == self.shared.latest_action.load(Ordering::Acquire)
            && self.playback_intent == PlaybackIntent::Playing
            && self.view.library_failure.is_none()
        {
            // Keep the existing admitted action. Automatic re-admission still
            // retires/checkpoints/revalidates through the atomic target path.
            self.successor_projection = None;
            self.queue_restart_successor(self.action);
        }
    }
    pub(super) fn queue_library_failure(&mut self, error: Arc<str>) {
        self.queues.halted = true;
        self.view.queues.restored = false;
        self.view.queues.busy = false;
        self.view.queues.persistence_error = Some(error.clone());
        self.queue_retain_failed_preparation(&error, false);
        if self.queues.job.as_ref().is_some_and(|job| job.preparation) {
            return;
        }
        if let Some(job) = self.queues.job.take()
            && job.external
        {
            self.queue_acknowledge(QueueAcknowledgment {
                ticket: job.ticket,
                operation: job.operation,
                outcome: QueueOutcome::Failed,
            });
        }
    }
    pub(super) fn queue_library_changed(&mut self) {
        self.retire_queue_display();
        if self.queues.initialized && self.view.queues.selected.is_some() {
            self.queues.catalog_dirty = true;
        }
        if self.queues.initialized && self.queues.active.is_some() {
            self.queues.library_dirty = true;
        }
    }
    /// The source-result owner refreshes its catalog without retiring audio.
    /// This original Queue lane verifies actual current member/source before
    /// any destructive reconcile; SQL already fenced affected future content.
    pub(super) fn queue_source_catalog_changed(&mut self) -> bool {
        let owned = self.queues.initialized && self.view.queues.selected.is_some();
        if owned {
            self.queue_library_changed();
        }
        owned
    }
    fn queue_start_catalog_refresh(&mut self) {
        self.queues.catalog_dirty = false;
        // Existing read-only State/Catalog lane. It cannot change the active
        // transport stamp, retire a source, or grant automatic playback.
        self.queue_start_job(self.action, Intent::Command(QueueCommand::Refresh));
        if let Some(job) = self.queues.job.as_mut() {
            job.catalog_only = true;
        }
    }
    pub(super) fn queue_observe(&mut self, snapshot: &DeviceSnapshot) {
        // A checkpoint or successor lookup may outlive the current output.
        // Only a transport transition can keep Playing intent during that gap.
        let observed_terminal = matches!(
            snapshot.state,
            DeviceState::Ended | DeviceState::DeviceLost | DeviceState::Error
        ) && self.queues.target.is_some_and(|target| target.generation == snapshot.generation);
        let bookkeeping = self.queues.job.as_ref().is_some_and(|job| {
            job.catalog_only
                || matches!(
                    job.intent,
                    Intent::Checkpoint | Intent::Verify | Intent::Successor | Intent::Boundary
                )
        });
        if (self.queues.job.is_none() || observed_terminal && bookkeeping)
            && self.queues.commands.is_empty()
            && self.pending_seek.is_none()
        {
            self.queues.effective = match snapshot.state {
                DeviceState::Playing | DeviceState::Draining => DesiredState::Playing,
                DeviceState::Paused | DeviceState::DeviceLost | DeviceState::Error => {
                    DesiredState::Paused
                }
                DeviceState::Stopped | DeviceState::Ended => DesiredState::Stopped,
                _ => self.queues.effective,
            };
        }
        if snapshot.clock_available
            && snapshot.played_position_frames > 0
            && let Some(member) = self.queues.candidate
        {
            self.queues.current = Some(member);
            if self
                .queues
                .target
                .is_some_and(|target| target.generation == snapshot.generation)
                && (matches!(snapshot.state, DeviceState::Playing | DeviceState::Draining)
                    || self.queues.job.is_none())
                && self
                    .queues
                    .retained_display
                    .is_some_and(|(_, generation, _)| generation != snapshot.generation)
            {
                self.retire_queue_display();
            }
            self.view.queues.position_provenance = Some(PositionProvenance::Consumed);
        }
    }
    pub(super) fn queue_promoted(&mut self, snapshot: &DeviceSnapshot) {
        if let Some(member) = self.queues.successor.take() {
            self.retire_queue_display();
            self.queues.current = Some(member);
            self.queues.candidate = Some(member);
            self.view.queues.target = Some(member.track);
            self.queue_continuation_bind(member, snapshot);
        }
    }
}

#[cfg(test)]
#[path = "../../dev/tests/application_queues.rs"]
mod queue_tests;

#[cfg(test)]
#[path = "../../dev/tests/startup_queue_retention.rs"]
mod startup_retention;

impl Application {
    pub fn queue_preparation_terminal_receipt(
        &self,
        ticket: QueueTicket,
    ) -> Option<QueuePreparationTerminalReceipt> {
        self.shared
            .snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .queues
            .terminal_receipt
            .as_ref()
            .filter(|receipt| receipt.ticket() == ticket && !receipt.consumed())
            .cloned()
    }
    /// Only an exact retained original receipt can acknowledge consumption.
    /// Refusal returns the same receipt; a stale ACK cannot clear a newer slot.
    pub fn acknowledge_queue_preparation_terminal_receipt(
        &self,
        receipt: QueuePreparationTerminalReceipt,
    ) -> Result<(), QueuePreparationTerminalReceipt> {
        if !std::sync::Weak::ptr_eq(&receipt.0.owner, &Arc::downgrade(&self.shared)) {
            return Err(receipt);
        }
        let Ok(commands) = self.shared.commands.try_lock() else {
            return Err(receipt);
        };
        let snapshot = self
            .shared
            .snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        match snapshot.queues.terminal_receipt.as_ref() {
            Some(current) if Arc::ptr_eq(&current.0, &receipt.0) => (),
            None if receipt.consumed() => return Ok(()),
            _ => return Err(receipt),
        }
        if receipt.consumed() {
            return Ok(());
        }
        // Request only. Success is returned on a later observation after the
        // original owner consumes this exact receipt and clears its reservation.
        receipt.0.requested.store(true, Ordering::Release);
        drop(snapshot);
        self.shared.signal_work_locked(&commands);
        Err(receipt)
    }
    /// Reservation disposition for collection close. Ok(false) still has a live
    /// preparation owner; Err is a bounded terminal failure, not a wait/replay
    /// instruction. Report it through the lifecycle failure acknowledgment path.
    /// Ok(true) proves only this reservation, not other router/UI owners.
    pub fn queue_preparation_cleanup_status(&self) -> Result<bool, Arc<str>> {
        let pending = self
            .shared
            .queue_preparation
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let view = self
            .shared
            .snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if pending.is_none()
            && view
                .queues
                .terminal_receipt
                .as_ref()
                .is_none_or(|r| r.consumed())
        {
            return Ok(true);
        }
        match &view.queues.preparation_cleanup_error {
            Some(error) => Err(error.clone()),
            None => Ok(false),
        }
    }
    /// Register the original action before any capture/build is dispatched on
    /// this application's LibraryWorker. The sole collection router owns SQL.
    pub fn begin_queue_preparation(
        &self,
        destination: PreparedDestination,
    ) -> Result<PreparationIntent, CommandAdmission> {
        self.begin_queue_preparation_at(destination, None)
    }
    /// Revision of the most recently admitted transport intent.
    pub fn transport_intent_epoch(&self) -> u64 {
        self.shared.latest_action.load(Ordering::Acquire)
    }
    /// A deferred play request may only prepare under its captured transport
    /// revision. Check against newer commands under the admission lock.
    pub fn begin_queue_preparation_at(
        &self,
        destination: PreparedDestination,
        expected_epoch: Option<u64>,
    ) -> Result<PreparationIntent, CommandAdmission> {
        let mut queue = self
            .shared
            .commands
            .try_lock()
            .map_err(|_| CommandAdmission::Busy)?;
        if self.shared.closing.load(Ordering::Acquire) {
            return Err(CommandAdmission::Closed);
        }
        if expected_epoch.is_some_and(|epoch| epoch != self.transport_intent_epoch()) {
            return Err(CommandAdmission::Superseded);
        }
        if queue.len() == ACTION_CAPACITY {
            return Err(CommandAdmission::Full);
        }
        let mut pending = self
            .shared
            .queue_preparation
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if pending.is_some()
            || self
                .shared
                .snapshot
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .queues
                .terminal_receipt
                .as_ref()
                .is_some_and(|r| !r.consumed())
        {
            return Err(CommandAdmission::Busy);
        }
        let ticket = self.shared.next_command_locked(&queue)?;
        if destination == PreparedDestination::Temporary {
            self.shared.fence_active_boundary_locked(&queue);
            self.shared.latest_action.store(ticket, Ordering::Release);
            self.shared.eq_live_fence.invalidate();
        }
        let intent = PreparationIntent {
            ticket: QueueTicket(ticket),
            action: self.shared.latest_action.load(Ordering::Acquire),
            destination,
            owner: Arc::downgrade(&self.shared),
        };
        *pending = Some(intent.ticket);
        queue.push_back((
            ticket,
            Command::Queue(QueueCommand::PreparationStarted(destination)),
        ));
        self.shared.signal_work_locked(&queue);
        Ok(intent)
    }
    /// Transfer ownership after dropping Prepared Reply. On admission failure,
    /// return the affine intent/receipt so its driver can retry or retire it.
    /// Even superseded work is accepted for retirement, never given new authority.
    pub fn complete_queue_preparation(
        &self,
        intent: PreparationIntent,
        prepared: w::actions::PreparedAction,
    ) -> Result<QueueTicket, PreparationAdmissionError> {
        self.submit_prepared_queue(QueueCommand::PreparedAction { intent, prepared })
    }
    pub fn complete_temporary_preparation(
        &self,
        intent: PreparationIntent,
        token: DraftToken,
    ) -> Result<QueueTicket, PreparationAdmissionError> {
        self.submit_prepared_queue(QueueCommand::PreparedTemporary { intent, token })
    }
    pub fn retry_queue_preparation(
        &self,
        command: QueueCommand,
    ) -> Result<QueueTicket, PreparationAdmissionError> {
        self.submit_prepared_queue(command)
    }
    /// Only after the collection router has resolved/retired every admitted
    /// builder and its replies. Does not cancel SQL or discard a token by itself.
    pub fn finish_retired_queue_preparation(
        &self,
        intent: PreparationIntent,
    ) -> Result<QueueTicket, PreparationAdmissionError> {
        self.submit_prepared_queue(QueueCommand::PreparationRetired(intent))
    }
    fn submit_prepared_queue(
        &self,
        command: QueueCommand,
    ) -> Result<QueueTicket, PreparationAdmissionError> {
        let Some(intent) = command.prepared_intent() else {
            return Err((CommandAdmission::Invalid, Box::new(command)));
        };
        if !std::sync::Weak::ptr_eq(&intent.owner, &Arc::downgrade(&self.shared))
            || matches!(&command, QueueCommand::PreparedTemporary { .. })
                && intent.destination != PreparedDestination::Temporary
        {
            return Err((CommandAdmission::Invalid, Box::new(command)));
        }
        if let QueueCommand::PreparedAction { prepared, .. } = &command {
            let destination = match prepared.token.destination() {
                w::actions::ActionDestination::Temporary => PreparedDestination::Temporary,
                w::actions::ActionDestination::Append(stamp) => PreparedDestination::Append(stamp),
                w::actions::ActionDestination::CreateQueue => PreparedDestination::CreateQueue,
                w::actions::ActionDestination::CreatePlaylist => {
                    PreparedDestination::CreatePlaylist
                }
            };
            if destination != intent.destination {
                return Err((CommandAdmission::Invalid, Box::new(command)));
            }
        }
        let ticket = intent.ticket;
        let Ok(mut queue) = self.shared.commands.try_lock() else {
            return Err((CommandAdmission::Busy, Box::new(command)));
        };
        if self.shared.closing.load(Ordering::Acquire) {
            return Err((CommandAdmission::Closed, Box::new(command)));
        }
        if *self
            .shared
            .queue_preparation
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            != Some(ticket)
        {
            return Err((CommandAdmission::Invalid, Box::new(command)));
        }
        if queue.len() == ACTION_CAPACITY {
            return Err((CommandAdmission::Full, Box::new(command)));
        }
        // Cleanup ownership survives Shared::retire_transport during Error or
        // Closing publication. The immutable intent carries the original ticket
        // and transport authority; zero is only this mailbox's retirement key.
        queue.push_back((0, Command::Queue(command)));
        self.shared.signal_work_locked(&queue);
        Ok(ticket)
    }
    pub fn try_queue_command(
        &self,
        command: QueueCommand,
    ) -> Result<QueueTicket, CommandAdmission> {
        if !command.ordinary_admission() {
            return Err(CommandAdmission::Invalid);
        }
        self.admit_command(Command::Queue(command), true)
            .map(QueueTicket)
    }
}
