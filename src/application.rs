//! Bounded application owner. UI commands/polls do no SQL, source I/O or joins.
//! One selected identity, one frozen playback query, one cancellable preparation
//! job and one actual playback owner. Close remains visible while owners join.
use crate::{
    import::ImportProgress,
    import_source,
    ownership::InstallationGuard,
    page::{MAX_PAGE_ROWS, Page, PageStamp},
    playback::{
        decoder::DecoderFormat,
        device::{
            DeviceControlError, DeviceFailure, DevicePlayback, DeviceSnapshot, DeviceState,
            DeviceTeardownFailure, EndpointPolicy, NativeFormat, OpenRequest, OutputMode,
        },
    },
    query::{Anchor, Direction, Navigation, Query, TrackId},
    settings::{self, Settings},
    storage::AppPaths,
    worker::{Admission, LibraryResult, LibrarySource, LibraryWorker, QueryToken, WorkerStatus},
};
use std::{
    collections::VecDeque,
    io,
    path::PathBuf,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, SyncSender},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

#[path = "application/metadata.rs"]
mod metadata_ui;
pub use metadata_ui::MetadataPresentation;
mod audio_settings;
#[path = "application/boundary_registration.rs"]
mod boundary_registration;
mod collection_router;
mod playback_resource_accounting;
mod queues;
// One new bounded inline continuation proof, no Arc/heap/source allocation.
pub(crate) const TUPLE_RESTART_INLINE_BYTES: usize = queues::TUPLE_RESTART_INLINE_BYTES;
/// New inline lineage plus one bounded Weak-held prior error allocation during
/// replacement. Current view/error payload is already charged by message slots.
pub(crate) const TUPLE_RAW_DIAGNOSTIC_BYTES: usize = 4096;
pub(crate) const TUPLE_RAW_DIAGNOSTIC_BACKING_BYTES: usize =
    TUPLE_RAW_DIAGNOSTIC_BYTES + 2 * std::mem::size_of::<usize>();
pub(crate) const TUPLE_RESTART_ROOT_BYTES: usize = TUPLE_RESTART_INLINE_BYTES
    + TUPLE_RAW_DIAGNOSTIC_BACKING_BYTES
    + std::mem::size_of::<Option<(u64, std::sync::Weak<str>)>>()
    + DISPLAY_ERROR_BYTES
    + 2 * std::mem::size_of::<usize>();
pub use collection_router::{
    CollectionAdmissionError, CollectionClient, CollectionCompletion,
    CollectionContinuationDelivery, CollectionContinuationSubscription, CollectionControl,
    CollectionLease, CollectionPayload, CollectionRow, DynamicReply, FieldActionProof,
};
pub use queues::{
    ConsumedQueueDisplay, PositionProvenance, PreparationAdmissionError, PreparationIntent,
    PreparedDestination, QueueAcknowledgment, QueueCommand, QueueOutcome,
    QueuePreparationTerminalReceipt, QueuePresentation, QueueRow, QueueTicket,
};
mod fields;
pub mod library_maintenance;
mod lyrics;
pub use lyrics::{LyricBudget, LyricDocument, LyricLease, LyricPresentation};
static NEXT_SETTINGS_REQUEST: AtomicU64 = AtomicU64::new(1);
mod settings_writer;
use audio_settings::SettingsRestart;
pub use audio_settings::{
    AudioApplyTarget, AudioPresentation, AudioReadbackTicket, AudioSaveAttempt, AudioSaveState,
    EqApplyTarget, SettingsApplyTarget,
};
pub use fields::{FieldApplyPhase, FieldDocumentSync, FieldPresentation};
mod eq;
mod owner_wake;
#[allow(unused_imports)] // Setup hook is supplied by the separately owned R slice.
pub(crate) use eq::{
    EQ_COMPILER_WORK_BYTES, EqCompileContext, EqOutputRetirementAck, EqOutputRetirementProof,
    EqSegmentRole,
};
pub use eq::{
    EqCoefficientCursor, EqCoefficientFailure, EqCoefficientGeometry, EqCoefficientProjection,
    EqCoefficientSnapshot, EqCoefficientUpdate,
};
pub use eq::{EqGainFacts, EqGainProjection, EqGainSnapshot, EqHeaderGainStatus};
pub use eq::{
    EqOperationPhase, EqOperationStatus, EqOutputPresentation, EqPresentation,
    PlaybackInterruptionNotice,
};
mod sources;
use sources::PendingMaintenance;
pub use sources::{SourceConfirmation, SourcePresentation, SourceRemovalProgress};

#[cfg(all(test, windows, feature = "original-startup-eq-diagnostics"))]
#[allow(unused_imports, reason = "Only the standalone EQ mains call these entry points")]
pub(crate) use eq::{run_f32_startup, run_f64_startup, run_gate_a, run_gate_b, run_integer_startup};

#[cfg(all(test, windows))]
#[path = "../dev/diagnostics/gate_a_native_20261024.rs"]
pub(crate) mod gate_a_native;

pub const ACTION_CAPACITY: usize = 16;
/// Explicit Exclusive encoding choice; source rate and channel count stay exact.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ExclusiveFormat {
    #[default]
    Float32,
    Pcm16,
    Pcm24,
    Pcm24In32,
    Pcm32,
}
impl ExclusiveFormat {
    #[cfg(test)]
    fn native(self, source: DecoderFormat) -> NativeFormat {
        let (container_bits, valid_bits, float) = match self {
            Self::Float32 => (32, 32, true),
            Self::Pcm16 => (16, 16, false),
            Self::Pcm24 => (24, 24, false),
            Self::Pcm24In32 => (32, 24, false),
            Self::Pcm32 => (32, 32, false),
        };
        NativeFormat {
            rate: source.sample_rate,
            channels: source.channels,
            container_bits,
            valid_bits,
            channel_mask: if source.channels == 1 { 4 } else { 3 },
            float,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApplicationCloseError {
    WorkerPanicked,
    Shutdown(Arc<str>),
}
impl std::fmt::Display for ApplicationCloseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::WorkerPanicked => f.write_str("Application worker panicked during close."),
            Self::Shutdown(error) => write!(f, "Application shutdown failed: {error}"),
        }
    }
}
impl std::error::Error for ApplicationCloseError {}
#[cfg(any(test, feature = "application-integration-controls"))]
type PlaybackFactory = Box<
    dyn Fn(
            crate::playback::app_engine::Handle,
            OpenRequest,
        ) -> Result<DevicePlayback, crate::playback::device::DeviceControlError>
        + Send,
>;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApplicationState {
    Starting,
    Ready,
    Closing,
    Closed,
    Error,
}
#[derive(Clone, Debug)]
pub struct PageLoadFailure {
    pub stamp: PageStamp,
    pub offset: u64,
    pub request_generation: u64,
    pub error: Arc<str>,
}
/// One serialized page call retains its original viewport/retry scope.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PageRequest {
    stamp: PageStamp,
    offset: u64,
    generation: u64,
    scope: u64,
}
/// Presentation authority is separate from retained seek intent and consumption.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PositionPresentation {
    #[default]
    Effective,
    Requested,
    SettledPaused(PausedPosition),
}
/// Created only by the owner from the original facade's settled control origin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PausedPosition {
    epoch: u64,
    track: TrackId,
    origin: crate::playback::device::ControlOrigin,
}
#[derive(Clone, Debug)]
pub struct ApplicationSnapshot {
    pub queues: QueuePresentation,
    pub state: ApplicationState,
    pub query_generation: u64,
    /// Exact frontend query request accepted by the owner; refreshes do not ack it.
    pub query_request_id: u64,
    pub database_generation: u64,
    pub page_offset: u64,
    pub count: u64,
    pub page: Option<Arc<Page>>,
    /// Two admitted pages for the continuous viewport; clones share reservations.
    pub viewport_pages: Vec<Arc<Page>>,
    pub page_error_generation: Option<u64>,
    pub page_request_generation: u64,
    /// Fixed two-slot terminal failures, each sharing <=2048-byte error text.
    pub page_failures: [Option<PageLoadFailure>; 2],
    pub selected: Option<TrackId>,
    /// Latest row request only; older UI tickets are explicitly superseded.
    pub row_ack: Option<RowAcknowledgment>,
    /// The transport identity is independent of the highlighted library row.
    pub playing: Option<TrackId>,
    /// One bounded transport projection survives library page/view changes.
    pub playing_title: Arc<str>,
    pub playing_artist: Arc<str>,
    /// Provenance projected atomically with the existing current-track labels.
    pub artwork_target: Option<Arc<crate::metadata::artwork::DisplayTarget>>,
    pub artwork_generation: u64,
    pub playback: Option<DeviceSnapshot>,
    /// Original action of the coherent actionable Seek publication. This is
    /// rechecked under command admission before any transport fence changes.
    pub seek_action: Option<u64>,
    pub position_presentation: PositionPresentation,
    pub requested_mode: OutputMode,
    pub exclusive_format: ExclusiveFormat,
    pub requested_format: Option<NativeFormat>,
    pub gain: f64,
    /// Latest processed gain preference, not a render or durable-save acknowledgment.
    pub gain_processed: u64,
    pub window_geometry: settings::WindowGeometry,
    pub columns: [u16; 4],
    pub motion_speed: settings::MotionSpeed,
    pub presentation: settings::PresentationSettings,
    pub presentation_ready: bool,
    /// Current owner intent, including source lookup and preparation.
    pub transport_stoppable: bool,
    pub transport_epoch: u64,
    /// Processed/retired action watermark, never an admitted-action proxy.
    pub transport_processed: u64,
    pub transport_ack: Option<TransportAcknowledgment>,
    /// Verified source duration, distinct from metadata's unknown zero.
    pub duration_frames: Option<u64>,
    pub sample_rate: u32,
    pub import: ImportProgress,
    pub sources: SourcePresentation,
    pub metadata: MetadataPresentation,
    pub fields: FieldPresentation,
    pub library_read: library_maintenance::LibraryReadView,
    pub lyrics: LyricPresentation,
    pub lyric_preferences: settings::LyricPreferences,
    pub audio: AudioPresentation,
    pub eq: EqPresentation,
    pub error: Option<Arc<str>>,
    /// Authenticated completed output-format change; separate informational occurrence.
    pub playback_interruption: Option<PlaybackInterruptionNotice>,
    /// Sticky one-owner fatal status; requires close/restart, never page Retry.
    pub library_failure: Option<Arc<str>>,
    /// Final owner/save failure, separate from ordinary import/playback errors.
    pub shutdown_error: Option<Arc<str>>,
}
impl Default for ApplicationSnapshot {
    fn default() -> Self {
        Self {
            queues: QueuePresentation::default(),
            state: ApplicationState::Starting,
            query_generation: 0,
            query_request_id: 0,
            database_generation: 0,
            page_offset: 0,
            count: 0,
            page: None,
            viewport_pages: Vec::new(),
            page_error_generation: None,
            page_request_generation: 0,
            page_failures: [None, None],
            selected: None,
            row_ack: None,
            playing: None,
            playing_title: "Nothing playing".into(),
            playing_artist: "".into(),
            artwork_target: None,
            artwork_generation: 0,
            playback: None,
            seek_action: None,
            position_presentation: PositionPresentation::Effective,
            requested_mode: OutputMode::Shared,
            exclusive_format: ExclusiveFormat::default(),
            requested_format: None,
            gain: 0.0,
            gain_processed: 0,
            window_geometry: settings::WindowGeometry::default(),
            columns: settings::default_columns(),
            motion_speed: settings::MotionSpeed::default(),
            presentation: settings::PresentationSettings::default(),
            presentation_ready: false,
            transport_stoppable: false,
            transport_epoch: 0,
            transport_processed: 0,
            transport_ack: None,
            duration_frames: None,
            sample_rate: 0,
            import: ImportProgress::default(),
            sources: SourcePresentation::default(),
            metadata: MetadataPresentation::default(),
            fields: FieldPresentation::default(),
            library_read: library_maintenance::LibraryReadView::default(),
            lyrics: LyricPresentation::default(),
            lyric_preferences: settings::LyricPreferences::default(),
            audio: AudioPresentation::default(),
            eq: EqPresentation::default(),
            error: None,
            playback_interruption: None,
            library_failure: None,
            shutdown_error: None,
        }
    }
}
#[derive(Debug)]
pub enum Command {
    Queue(QueueCommand),
    /// Only admitted through try_row; its ticket retains frontend intent age.
    Row {
        ticket: RowTicket,
        track: TrackId,
        stamp: PageStamp,
    },
    Query(Query),
    QueryRequest {
        query: Query,
        request_id: u64,
    },
    Page {
        offset: u64,
        query_generation: u64,
    },
    Viewport {
        offsets: [u64; 2],
        query_generation: u64,
    },
    /// Explicit user retry; stale requests cannot reset a newer page scope.
    RetryPages {
        query_generation: u64,
        request_generation: u64,
    },
    SelectStamped {
        track: TrackId,
        stamp: PageStamp,
    },
    Select {
        track: TrackId,
        query_generation: u64,
    },
    /// Selection and playback intent from one admitted UI row. Never resolve
    /// a rejected activation through the previously highlighted identity.
    Activate {
        track: TrackId,
        stamp: PageStamp,
    },
    Play,
    /// Pause retires active/pending intent; stale Play cannot revive it.
    PlayPause {
        pause: bool,
        expected_epoch: u64,
    },
    /// Only try_play_pause admits this tracked central-button request.
    TrackedPlayPause {
        pause: bool,
        expected_epoch: u64,
        predecessor: Option<TransportTicket>,
    },
    /// Explicit system media intent, admitted only by try_media_command.
    TrackedMedia(MediaCommand),
    ApplyAudio(AudioApplyTarget),
    ApplyEq(EqApplyTarget),
    Pause,
    Stop,
    Previous,
    Next,
    Seek {
        seconds: f64,
        track: TrackId,
        generation: u64,
        source_session: u64,
    },
    LyricSeek(crate::lyrics_contract::CueAction),
    FieldFrontend,
    FieldRow {
        ticket: RowTicket,
        track: TrackId,
        projection: crate::library_fields::projection::ProjectionStamp,
    },
    Gain(f64),
    /// Created only by try_gain/try_command admission under the gain mailbox lock.
    AdmittedGain {
        gain: f64,
        sequence: u64,
    },
    Mode(OutputMode),
    ExclusiveFormat(ExclusiveFormat),
    Import(PathBuf),
    ImportSource {
        kind: crate::worker::SourceKind,
        path: PathBuf,
    },
    ListSources {
        after: i64,
    },
    SourceWindow {
        request: crate::source_viewport::Request,
        retained: [u64; 2],
    },
    SourceWindowConsumed {
        serial: u64,
        retained: [u64; 2],
    },
    WindowSourceRemoval {
        action: crate::source_viewport::Action,
        path: String,
    },
    RequestSourceRemoval {
        id: crate::worker::SourceId,
        page_request: u64,
    },
    ConfirmSourceRemoval {
        token: u64,
    },
    CancelSourceRemoval {
        token: u64,
    },
    CancelImport,
    LibraryRead(library_maintenance::LibraryReadIntent),
    RefreshMetadata {
        saved_revision: u64,
    },
    CancelMetadataRefresh {
        request_id: u64,
    },
    MetadataVisible(bool),
    MetadataCapture(Arc<crate::metadata::artwork::DisplayTarget>),
    MetadataPage {
        next: bool,
        request_id: u64,
    },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandAdmission {
    Busy,
    Full,
    Closed,
    Invalid,
    Superseded,
}
/// Opaque identity from the existing checked playback-action sequence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TransportTicket(u64);
/// Explicit desired state or manual navigation from the Windows media session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaCommand {
    Play,
    Pause,
    Previous,
    Next,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransportRejection {
    Stale,
    NoSelection,
    Unavailable,
    Control,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransportOutcome {
    Accepted,
    Rejected(TransportRejection),
    Superseded,
    Cancelled,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TransportAcknowledgment {
    pub ticket: TransportTicket,
    pub outcome: TransportOutcome,
    /// Retirement generation after processing; also guards predecessor chains.
    epoch: u64,
}
impl ApplicationSnapshot {
    /// A copied or default snapshot cannot turn a scalar request into settlement.
    pub fn settled_paused_position(&self) -> Option<u64> {
        let PositionPresentation::SettledPaused(receipt) = self.position_presentation else {
            return None;
        };
        let playback = self.playback.as_ref()?;
        (self.state == ApplicationState::Ready
            && self.library_failure.is_none()
            && self.transport_epoch == receipt.epoch
            && self.playing == Some(receipt.track)
            && playback.source_session == receipt.origin.source_session
            && playback.generation == receipt.origin.generation
            && playback.requested_position_frames == Some(receipt.origin.frame)
            && playback.state == DeviceState::Paused
            && playback.output_stop_acknowledged
            && playback.worker_completed
            && playback.preparation.is_none()
            && playback.failure.is_none()
            && playback.teardown_failure.is_none())
        .then_some(receipt.origin.frame)
    }
    pub fn transport_settled(&self, ticket: TransportTicket) -> bool {
        self.transport_processed >= ticket.0
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowTicket {
    id: u64,
    transport_epoch: u64,
    activate: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowOutcome {
    Accepted,
    Rejected,
    Superseded,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowAcknowledgment {
    pub ticket: RowTicket,
    pub outcome: RowOutcome,
}
/// The complete frontend row state: one deferred or submitted request.
/// Shared by presentation and deterministic full-owner regression probes.
#[derive(Clone, Copy, Debug)]
pub struct RowIntent {
    pub index: i32,
    stamp: PageStamp,
    ticket: RowTicket,
    submitted: bool,
    finished: Option<RowOutcome>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowProgress {
    Pending,
    Submitted(TrackId),
    Finished(RowOutcome),
}
impl RowIntent {
    pub fn new(index: i32, stamp: PageStamp, ticket: RowTicket) -> Self {
        Self {
            index,
            stamp,
            ticket,
            submitted: false,
            finished: None,
        }
    }
    fn finish(&mut self, outcome: RowOutcome) -> RowProgress {
        self.finished = Some(outcome);
        RowProgress::Finished(outcome)
    }
    pub fn cancel_unsubmitted(&mut self) -> bool {
        if !self.submitted {
            self.finish(RowOutcome::Superseded);
            return true;
        }
        self.finished.is_some()
    }
    /// Submitted rows keep their acknowledgment path even when scrolled away.
    pub fn displace(&mut self, offsets: [u64; 2]) -> bool {
        if !self.submitted
            && (self.index < 0
                || !offsets
                    .contains(&(self.index as u64 / MAX_PAGE_ROWS as u64 * MAX_PAGE_ROWS as u64)))
        {
            return self.cancel_unsubmitted();
        }
        self.finished.is_some()
    }
    pub fn advance(
        &mut self,
        app: &Application,
        snapshot: &ApplicationSnapshot,
        selected_index: i32,
        identity: Option<(TrackId, PageStamp)>,
    ) -> RowProgress {
        if let Some(outcome) = self.finished {
            return RowProgress::Finished(outcome);
        }
        let stamp = PageStamp {
            query_generation: snapshot.query_generation,
            db_generation: snapshot.database_generation,
        };
        if self.stamp != stamp || self.index != selected_index {
            return self.finish(RowOutcome::Superseded);
        }
        if let Some(outcome) = app.row_outcome(self.ticket, snapshot) {
            return self.finish(outcome);
        }
        if snapshot.library_failure.is_some() {
            return self.finish(RowOutcome::Rejected);
        }
        if !self.submitted
            && (snapshot.state != ApplicationState::Ready
                || snapshot.page_failures.iter().flatten().any(|failure| {
                    failure.stamp == self.stamp
                        && failure.request_generation == snapshot.page_request_generation
                        && failure.offset
                            == self.index as u64 / MAX_PAGE_ROWS as u64 * MAX_PAGE_ROWS as u64
                }))
        {
            return self.finish(RowOutcome::Rejected);
        }
        if !self.submitted
            && let Some((track, stamp)) = identity.filter(|(_, stamp)| *stamp == self.stamp)
        {
            match app.try_row(self.ticket, track, stamp) {
                Ok(ticket) => {
                    self.ticket = ticket;
                    self.submitted = true;
                    return RowProgress::Submitted(track);
                }
                Err(CommandAdmission::Busy | CommandAdmission::Full) => (),
                Err(_) => return self.finish(RowOutcome::Superseded),
            }
        }
        RowProgress::Pending
    }
}
impl Command {
    fn coalesces(&self, other: &Self) -> bool {
        matches!(
            (self, other),
            (
                Self::Query(_) | Self::QueryRequest { .. },
                Self::Query(_) | Self::QueryRequest { .. }
            ) | (Self::Page { .. }, Self::Page { .. })
                | (Self::Viewport { .. }, Self::Viewport { .. })
                | (Self::RetryPages { .. }, Self::RetryPages { .. })
                | (Self::Seek { .. }, Self::Seek { .. })
                | (
                    Self::Gain(_) | Self::AdmittedGain { .. },
                    Self::Gain(_) | Self::AdmittedGain { .. }
                )
                | (Self::Mode(_), Self::Mode(_))
                | (Self::ExclusiveFormat(_), Self::ExclusiveFormat(_))
        )
    }
    fn settings_restart(&self) -> Option<SettingsRestart> {
        match *self {
            Self::ApplyAudio(target) => Some(SettingsRestart::Audio(target)),
            Self::ApplyEq(target) => Some(SettingsRestart::Equalizer(target)),
            _ => None,
        }
    }
    fn valid(&self) -> bool {
        match self {
            Self::Queue(command) => command.ordinary_admission(),
            Self::MetadataCapture(target) => !target.source.object_key.is_empty() && target.source.object_key.len()<=128 && target.source.size<=i64::MAX as u64,
            Self::Row { .. } | Self::TrackedPlayPause { .. } | Self::TrackedMedia(_) | Self::AdmittedGain { .. } => false,
            Self::QueryRequest { request_id, .. } => *request_id != 0,
            Self::LyricSeek(_) | Self::FieldRow { .. } | Self::ApplyAudio(_) | Self::ApplyEq(_) => false,
            Self::Gain(v) => v.is_finite() && (0.0..=1.0).contains(v),
            Self::Seek { seconds, .. } => seconds.is_finite() && *seconds >= 0.0,
            Self::ListSources { after } => *after >= 0,
            Self::Import(path) | Self::ImportSource { path, .. } => {
                path.is_absolute()
                    && path.as_os_str().as_encoded_bytes().len() <= import_source::MAX_PATH_BYTES
            }
            Self::Page { offset, .. } => *offset <= i64::MAX as u64,
            Self::Viewport { offsets, .. } => offsets
                .iter()
                .all(|v| *v <= i64::MAX as u64 && v.is_multiple_of(128)),
            _ => true,
        }
    }
    fn affects_live_eq(&self) -> bool {
        self.fences_playback()
            || matches!(
                self,
                Self::Gain(_)
                    | Self::AdmittedGain { .. }
                    | Self::Mode(_)
                    | Self::ExclusiveFormat(_)
                    | Self::RefreshMetadata { .. }
            )
    }
    fn fences_playback(&self) -> bool {
        // A source confirmation carries no authoritative selected-membership
        // effect. Its original SQL owner fences relevant availability changes
        // before publication; unrelated or stale confirmations preserve this
        // transport epoch and the current boundary/live processing reservation.
        if let Self::Row { ticket, .. } = self {
            return ticket.activate;
        }
        if let Self::Queue(command) = self {
            return command.fences_playback();
        }
        matches!(
            self,
            Self::Play
                | Self::PlayPause { .. }
                | Self::TrackedPlayPause { .. }
                  | Self::TrackedMedia(_)
                | Self::Activate { .. }
                | Self::Pause
                | Self::Stop
                | Self::Previous
                | Self::Next
                | Self::Seek { .. }
                | Self::LyricSeek(_)
                | Self::Mode(_)
                | Self::ExclusiveFormat(_)
        )
    }
}
struct Shared {
    prepared_artwork:Mutex<Option<crate::metadata::artwork::Core>>,
    active_boundary: Mutex<Option<boundary_registration::Registration>>,
    collections: Mutex<collection_router::Mailbox>,
    eq_live_fence: Arc<crate::playback::typed_transport::dsp::LiveFence>,
    commands: Mutex<VecDeque<(u64, Command)>>,
    wake: Arc<owner_wake::OwnerWake>,
    work_pending: Arc<AtomicBool>,
    render_work_callback: std::sync::OnceLock<Arc<dyn Fn() + Send + Sync>>,
    #[cfg(test)]
    eq_probe_epoch: Arc<AtomicU64>,
    closing: Arc<AtomicBool>,
    latest_action: AtomicU64,
    next_command: AtomicU64,
    queue_preparation: Mutex<Option<QueueTicket>>,
    latest_row: AtomicU64,
    latest_gain: AtomicU64,
    snapshot: Mutex<ApplicationSnapshot>,
    presentation: Mutex<Option<(settings::WindowGeometry, [u16; 4])>>,
    presentation_speed: Mutex<Option<settings::MotionSpeed>>,
    presentation_preferences: Mutex<Option<settings::PresentationSettings>>,
    lyric_preferences: Mutex<Option<settings::LyricPreferences>>,
    metadata_save: Mutex<settings_writer::SaveMailbox>,
    eq: Mutex<eq::Mailbox>,
    #[cfg(test)]
    metadata_write_gate: Arc<crate::playback::device::DeviceTestGate>,
    #[cfg(test)]
    field_mirror_test_gate: std::sync::OnceLock<Arc<crate::playback::device::DeviceTestGate>>,
    #[cfg(test)]
    prepared_command_test_gate: Arc<crate::playback::device::DeviceTestGate>,
    #[cfg(test)]
    boundary_activation_test_gate: Arc<crate::playback::device::DeviceTestGate>,
    #[cfg(test)]
    count_stamp: Mutex<Option<PageStamp>>,
    #[cfg(test)]
    closing_publications: AtomicU64,
    #[cfg(test)]
    gain_admission_gate: Arc<crate::playback::device::DeviceTestGate>,
}
impl Shared {
    /// Caller holds the command admission lock. Queue tickets and transport
    /// actions share ordering, while only actual transport updates latest_action.
    fn next_command_locked(
        &self,
        _queue: &std::sync::MutexGuard<'_, VecDeque<(u64, Command)>>,
    ) -> Result<u64, CommandAdmission> {
        let next = self
            .next_command
            .load(Ordering::Acquire)
            .max(self.latest_action.load(Ordering::Acquire))
            .checked_add(1)
            .ok_or(CommandAdmission::Closed)?;
        self.next_command.store(next, Ordering::Release);
        Ok(next)
    }
    /// Completion notifications share the wait mutex and a coalescing predicate.
    /// A signal between the last poll and wait must survive until the next turn.
    fn signal_work(&self) {
        let queue = self.commands.lock().unwrap_or_else(|e| e.into_inner());
        self.signal_work_locked(&queue);
    }
    // UI callers reserve this guard with try_lock before mailbox mutation;
    // completion owners may use the blocking signal_work helper above.
    fn signal_work_locked(&self, _queue: &std::sync::MutexGuard<'_, VecDeque<(u64, Command)>>) {
        self.work_pending.store(true, Ordering::Release);
        self.wake.notify_one();
    }
    /// Install off render. The cached callback retains only its small wake
    /// handle, never Shared, and uses no commands/control mutex when invoked.
    fn render_progress_wake(&self) -> Arc<dyn Fn() + Send + Sync> {
        self.render_work_callback
            .get_or_init(|| {
                let wake = self.wake.clone();
                Arc::new(move || wake.notify_owner())
            })
            .clone()
    }
    fn wait_for_work(&self, timeout: Duration) {
        self.wake.bind_current();
        let queue = self.commands.lock().unwrap_or_else(|e| e.into_inner());
        let wait =
            queue.is_empty() && !self.wake.take_pending() && !self.closing.load(Ordering::Acquire);
        drop(queue);
        if wait {
            self.wake.park(timeout);
        }
    }
    fn take_command(&self) -> Option<(u64, Command)> {
        let mut queue = self.commands.lock().unwrap_or_else(|e| e.into_inner());
        let command = queue.pop_front()?;
        if let Some(restart) = command.1.settings_restart() {
            // This request is leaving the mailbox, but its queue job has not
            // been published yet. Revoke both old buttons before another
            // callback can acquire the same restart origin.
            let mut snapshot = self.snapshot.lock().unwrap_or_else(|e| e.into_inner());
            let origin = restart.origin();
            if snapshot.audio.apply_target.is_some_and(|target| target.with_revision(()) == origin) {
                snapshot.audio.apply_target = None;
            }
            if snapshot.eq.apply_target.is_some_and(|target| target.with_revision(()) == origin) {
                snapshot.eq.apply_target = None;
            }
        }
        Some(command)
    }
    fn take_stop_for_close(&self) -> Option<u64> {
        let mut queue = self.commands.lock().unwrap_or_else(|e| e.into_inner());
        let index = queue.iter().rposition(|(_, command)| matches!(command, Command::Stop))?;
        queue.remove(index).map(|(action, _)| action)
    }
    fn retire_transport(&self, view: &mut ApplicationSnapshot) {
        let mut queue = self.commands.lock().unwrap_or_else(|e| e.into_inner());
        let horizon = self.latest_action.load(Ordering::Acquire);
        queue.retain(|(action, _)| *action == 0);
        view.transport_processed = horizon;
        view.transport_ack = (horizon != 0).then_some(TransportAcknowledgment {
            ticket: TransportTicket(horizon),
            outcome: TransportOutcome::Cancelled,
            epoch: view.transport_epoch,
        });
        view.transport_stoppable = false;
        view.audio.apply_target = None;
        view.audio.applying_revision = None;
        view.eq.apply_target = None;
        view.eq.applying_revision = None;
    }
}
pub struct Application {
    shared: Arc<Shared>,
    owner: Mutex<(Option<JoinHandle<()>>,bool)>,
}
impl Application {
    /// Allocate one frontend row intent. No media/SQL work or queue growth.
    pub fn begin_row(&self, activate: bool) -> Result<RowTicket, CommandAdmission> {
        let _queue = self
            .shared
            .commands
            .try_lock()
            .map_err(|_| CommandAdmission::Busy)?;
        if self.shared.closing.load(Ordering::Acquire) {
            return Err(CommandAdmission::Closed);
        }
        let id = self
            .shared
            .latest_row
            .try_update(Ordering::AcqRel, Ordering::Acquire, |v| v.checked_add(1))
            .map_err(|_| CommandAdmission::Closed)?
            + 1;
        Ok(RowTicket {
            id,
            transport_epoch: self.shared.latest_action.load(Ordering::Acquire),
            activate,
        })
    }
    pub fn row_outcome(
        &self,
        ticket: RowTicket,
        snapshot: &ApplicationSnapshot,
    ) -> Option<RowOutcome> {
        if self.shared.closing.load(Ordering::Acquire)
            || ticket.id != self.shared.latest_row.load(Ordering::Acquire)
            || (ticket.activate
                && ticket.transport_epoch != self.shared.latest_action.load(Ordering::Acquire))
        {
            return Some(RowOutcome::Superseded);
        }
        snapshot
            .row_ack
            .filter(|ack| ack.ticket == ticket)
            .map(|ack| ack.outcome)
    }
    /// Validate intent age under the same lock as newer transport admission.
    /// A successful activation returns its admitted epoch for acknowledgment.
    pub fn try_row(
        &self,
        mut ticket: RowTicket,
        track: TrackId,
        stamp: PageStamp,
    ) -> Result<RowTicket, CommandAdmission> {
        let mut queue = self
            .shared
            .commands
            .try_lock()
            .map_err(|_| CommandAdmission::Busy)?;
        if self.shared.closing.load(Ordering::Acquire) {
            return Err(CommandAdmission::Closed);
        }
        if ticket.id != self.shared.latest_row.load(Ordering::Acquire)
            || (ticket.activate
                && ticket.transport_epoch != self.shared.latest_action.load(Ordering::Acquire))
        {
            return Err(CommandAdmission::Superseded);
        }
        if queue.len() == ACTION_CAPACITY {
            return Err(CommandAdmission::Full);
        }
        let action = if ticket.activate {
            let action = self.shared.next_command_locked(&queue)?;
            self.shared.fence_active_boundary_locked(&queue);
            self.shared.latest_action.store(action, Ordering::Release);
            ticket.transport_epoch = action;
            action
        } else {
            0
        };
        queue.push_back((
            action,
            Command::Row {
                ticket,
                track,
                stamp,
            },
        ));
        if ticket.activate {
            self.shared.eq_live_fence.invalidate();
        }
        #[cfg(test)]
        self.shared.eq_probe_epoch.fetch_add(1, Ordering::AcqRel);
        self.shared.wake.notify_one();
        Ok(ticket)
    }
    /// Bounded final settings mailbox. Close reads it even when command draining
    /// has stopped; sampling never writes settings on the presentation thread.
    pub fn set_presentation(&self, window: settings::WindowGeometry, columns: [u16; 4]) {
        if columns.iter().all(|v| (40..=2000).contains(v)) {
            *self
                .shared
                .presentation
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = Some((window, columns));
        }
    }
    /// A fixed final preference slot survives close before command draining.
    /// Bounded latest-value slot; settings I/O remains on the installation owner.
    pub fn allocate_settings_request(&self) -> Result<u64, CommandAdmission> {
        NEXT_SETTINGS_REQUEST
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| n.checked_add(1))
            .map_err(|_| CommandAdmission::Closed)
    }
    pub fn set_presentation_preferences(&self, value: settings::PresentationSettings) {
        if value.validate().is_ok() {
            *self
                .shared
                .presentation_preferences
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = Some(value);
        }
    }
    pub fn set_lyric_preferences(&self, value: settings::LyricPreferences) {
        if value.validate().is_ok() {
            *self
                .shared
                .lyric_preferences
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = Some(value);
        }
    }
    pub fn set_motion_speed(&self, speed: settings::MotionSpeed) {
        *self
            .shared
            .presentation_speed
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(speed);
    }
    pub fn start() -> io::Result<Self> {
        Self::spawn(None)
    }
    pub fn start_at(paths: AppPaths) -> io::Result<Self> {
        Self::spawn(Some(paths))
    }
    /// Interactive original main transfers the already acquired installation
    /// handle. No second lock, settings read or directory creation on the UI.
    pub fn start_owned(paths: AppPaths, installation: Arc<InstallationGuard>) -> io::Result<Self> {
        if !installation.covers(&paths) { return Err(io::Error::other("Installation ownership does not cover application paths.")); }
        Self::spawn_owned_configured(Some(paths), Some(installation),
            #[cfg(any(test, feature = "application-integration-controls"))] None,
            #[cfg(test)] None)
    }
    fn spawn(paths: Option<AppPaths>) -> io::Result<Self> {
        Self::spawn_inner(
            paths,
            #[cfg(any(test, feature = "application-integration-controls"))]
            None,
        )
    }
    #[cfg(any(test, feature = "application-integration-controls"))]
    pub(crate) fn spawn_with_factory(
        paths: AppPaths,
        factory: impl Fn(
            crate::playback::app_engine::Handle,
            OpenRequest,
        ) -> Result<DevicePlayback, crate::playback::device::DeviceControlError>
        + Send
        + 'static,
    ) -> io::Result<Self> {
        Self::spawn_inner(Some(paths), Some(Box::new(factory)))
    }
    #[cfg(test)]
    fn spawn_with_startup_scenario(
        paths: AppPaths,
        factory: PlaybackFactory,
        scenario: Arc<startup_probe::Scenario>,
    ) -> io::Result<Self> {
        Self::spawn_inner_configured(Some(paths), Some(factory), Some(scenario))
    }
    fn spawn_inner(
        paths: Option<AppPaths>,
        #[cfg(any(test, feature = "application-integration-controls"))] factory: Option<PlaybackFactory>,
    ) -> io::Result<Self> {
        Self::spawn_inner_configured(
            paths,
            #[cfg(any(test, feature = "application-integration-controls"))]
            factory,
            #[cfg(test)]
            None,
        )
    }
    fn spawn_inner_configured(
        paths: Option<AppPaths>,
        #[cfg(any(test, feature = "application-integration-controls"))] factory: Option<PlaybackFactory>,
        #[cfg(test)] startup: Option<Arc<startup_probe::Scenario>>,
    ) -> io::Result<Self> {
        Self::spawn_owned_configured(paths, None,
            #[cfg(any(test, feature = "application-integration-controls"))] factory,
            #[cfg(test)] startup)
    }
    fn spawn_owned_configured(
        paths: Option<AppPaths>, installation: Option<Arc<InstallationGuard>>,
        #[cfg(any(test, feature = "application-integration-controls"))] factory: Option<PlaybackFactory>,
        #[cfg(test)] startup: Option<Arc<startup_probe::Scenario>>,
    ) -> io::Result<Self> {
        #[cfg(feature = "row-input-diagnostics")]
        crate::collections::navigation_timing::initialize();
        let work_pending = Arc::new(AtomicBool::new(false));
        let wake = Arc::new(owner_wake::OwnerWake::new(work_pending.clone()));
        let shared = Arc::new(Shared {
            prepared_artwork:Mutex::new(None),
            active_boundary: Mutex::new(None),
            collections: Mutex::new(Default::default()),
            eq_live_fence: Arc::new(crate::playback::typed_transport::dsp::LiveFence::default()),
            commands: Mutex::new(VecDeque::with_capacity(ACTION_CAPACITY)),
            wake,
            work_pending,
            render_work_callback: std::sync::OnceLock::new(),
            #[cfg(test)]
            eq_probe_epoch: Arc::new(AtomicU64::new(0)),
            closing: Arc::new(AtomicBool::new(false)),
            latest_action: AtomicU64::new(0),
            next_command: AtomicU64::new(0),
            queue_preparation: Mutex::new(None),
            latest_row: AtomicU64::new(0),
            latest_gain: AtomicU64::new(0),
            snapshot: Mutex::new(ApplicationSnapshot::default()),
            presentation: Mutex::new(None),
            presentation_speed: Mutex::new(None),
            presentation_preferences: Mutex::new(None),
            lyric_preferences: Mutex::new(None),
            metadata_save: Mutex::new(Default::default()),
            eq: Mutex::new(Default::default()),
            #[cfg(test)]
            metadata_write_gate: Arc::default(),
            #[cfg(test)]
            field_mirror_test_gate: std::sync::OnceLock::new(),
            #[cfg(test)]
            prepared_command_test_gate: Arc::default(),
            #[cfg(test)]
            boundary_activation_test_gate: Arc::default(),
            #[cfg(test)]
            count_stamp: Mutex::new(None),
            #[cfg(test)]
            closing_publications: AtomicU64::new(0),
            #[cfg(test)]
            gain_admission_gate: Arc::default(),
        });
        let worker = shared.clone();
        let owner = thread::Builder::new()
            .name("kouphonic-application".into())
            .spawn(move || {
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    run(
                        worker.clone(),
                        paths,
                        installation,
                        #[cfg(any(test, feature = "application-integration-controls"))]
                        factory,
                        #[cfg(test)]
                        startup,
                    )
                }))
                .is_err()
                {
                    worker.closing.store(true, Ordering::Release);
                    eq::interrupt_unstarted(&worker);
                    let mut terminal = ApplicationSnapshot::default();
                    worker.retire_transport(&mut terminal);
                    let mut view = worker.snapshot.lock().unwrap_or_else(|e| e.into_inner());
                    view.transport_processed = terminal.transport_processed;
                    view.transport_ack = terminal.transport_ack;
                    view.transport_stoppable = false;
                    view.state = ApplicationState::Error;
                    view.error =
                        Some("Application worker panicked; owned workers were joined.".into());
                    view.shutdown_error = view.error.clone();
                    worker.closing.store(true, Ordering::Release);
                }
            })?;
        Ok(Self {
            shared,
            owner: Mutex::new((Some(owner),false)),
        })
    }
    pub fn try_command(&self, command: Command) -> Result<(), CommandAdmission> {
        if let Command::Gain(gain) = command {
            return self.try_gain(gain).map(|_| ());
        }
        self.admit_command(command, false).map(|_| ())
    }
    /// A gain-only sequence orders preference feedback without fencing playback.
    /// Rejection leaves the prior queued gain and its sequence unchanged.
    pub fn try_gain(&self, gain: f64) -> Result<u64, CommandAdmission> {
        if self.shared.closing.load(Ordering::Acquire) {
            return Err(CommandAdmission::Closed);
        }
        if !Command::Gain(gain).valid() {
            return Err(CommandAdmission::Invalid);
        }
        let mut queue = self
            .shared
            .commands
            .try_lock()
            .map_err(|_| CommandAdmission::Busy)?;
        if self.shared.closing.load(Ordering::Acquire) {
            return Err(CommandAdmission::Closed);
        }
        #[cfg(test)]
        self.shared.gain_admission_gate.pass();
        let old = queue
            .iter()
            .position(|(_, command)| Command::Gain(gain).coalesces(command));
        if old.is_none() && queue.len() == ACTION_CAPACITY {
            return Err(CommandAdmission::Full);
        }
        let sequence = self
            .shared
            .latest_gain
            .load(Ordering::Acquire)
            .checked_add(1)
            .ok_or(CommandAdmission::Closed)?;
        if let Some(index) = old {
            queue.remove(index);
        }
        self.shared.eq_live_fence.invalidate();
        queue.push_back((0, Command::AdmittedGain { gain, sequence }));
        self.shared.latest_gain.store(sequence, Ordering::Release);
        #[cfg(test)]
        self.shared.eq_probe_epoch.fetch_add(1, Ordering::AcqRel);
        self.shared.wake.notify_one();
        Ok(sequence)
    }
    /// Admission and ticket allocation share the existing bounded mailbox lock.
    pub fn try_field_row(
        &self,
        ticket: RowTicket,
        track: TrackId,
        projection: crate::library_fields::projection::ProjectionStamp,
    ) -> Result<RowTicket, CommandAdmission> {
        if ticket.activate {
            return Err(CommandAdmission::Invalid);
        }
        self.admit_command(
            Command::FieldRow {
                ticket,
                track,
                projection,
            },
            true,
        )
        .map(|_| ticket)
    }
    pub fn try_lyric_seek(
        &self,
        cue: crate::lyrics_contract::CueAction,
    ) -> Result<TransportTicket, CommandAdmission> {
        self.admit_command(Command::LyricSeek(cue), true)
            .map(TransportTicket)
    }
    /// Explicit media commands share ordinary transport ordering and receipts.
    /// They do not reuse a central toggle's predecessor after navigation.
    pub fn try_media_command(&self, command: MediaCommand) -> Result<TransportTicket, CommandAdmission> {
        self.admit_command(Command::TrackedMedia(command), true).map(TransportTicket)
    }
    pub fn try_play_pause(
        &self,
        pause: bool,
        expected_epoch: u64,
        predecessor: Option<TransportTicket>,
    ) -> Result<TransportTicket, CommandAdmission> {
        self.admit_command(
            Command::TrackedPlayPause {
                pause,
                expected_epoch,
                predecessor,
            },
            true,
        )
        .map(TransportTicket)
    }
    fn admit_command(&self, command: Command, tracked: bool) -> Result<u64, CommandAdmission> {
        if self.shared.closing.load(Ordering::Acquire) {
            return Err(CommandAdmission::Closed);
        }
        if !tracked && !command.valid() {
            return Err(CommandAdmission::Invalid);
        }
        let mut queue = self
            .shared
            .commands
            .try_lock()
            .map_err(|_| CommandAdmission::Busy)?;
        if self.shared.closing.load(Ordering::Acquire) {
            return Err(CommandAdmission::Closed);
        }
        if let Command::TrackedPlayPause {
            predecessor: Some(ticket),
            ..
        } = &command
            && ticket.0 != self.shared.latest_action.load(Ordering::Acquire)
        {
            return Err(CommandAdmission::Superseded);
        }
        let _audio_save = if let Command::ApplyAudio(target) = command {
            let published = self.shared.snapshot.try_lock().map_err(|_| CommandAdmission::Busy)?
                .audio.apply_target;
            if published != Some(target)
                || target.transport_action != self.shared.latest_action.load(Ordering::Acquire)
            {
                return Err(CommandAdmission::Superseded);
            }
            let save = self.shared.metadata_save.try_lock().map_err(|_| CommandAdmission::Busy)?;
            if save.audio.is_some() {
                return Err(CommandAdmission::Superseded);
            }
            Some(save)
        } else {
            None
        };
        if let Command::ApplyEq(target) = command {
            let published = self.shared.snapshot.try_lock().map_err(|_| CommandAdmission::Busy)?
                .eq.apply_target;
            if published != Some(target)
                || target.transport_action != self.shared.latest_action.load(Ordering::Acquire)
                || self.shared.eq.try_lock().map_err(|_| CommandAdmission::Busy)?.save_pending()
            {
                return Err(CommandAdmission::Superseded);
            }
        }
        if let Some(restart) = command.settings_restart()
            && let Some(first) = queue.iter().filter_map(|(_, command)| command.settings_restart())
                .find(|queued| queued.origin() == restart.origin())
        {
            // A repeated click shares its original admission. A different
            // action or revision must wait for the first request to retire.
            return if first == restart { Ok(0) } else { Err(CommandAdmission::Busy) };
        }
        let seek_origin = match &command {
            Command::Seek {
                track,
                generation,
                source_session,
                ..
            } => Some((*track, *generation, *source_session)),
            _ => None,
        };
        if let Some((track, generation, session)) = seek_origin {
            if !command.valid() {
                return Err(CommandAdmission::Invalid);
            }
            let snapshot = self
                .shared
                .snapshot
                .try_lock()
                .map_err(|_| CommandAdmission::Busy)?;
            let latest = self.shared.latest_action.load(Ordering::Acquire);
            // Repeated edits may replace a still-queued seek from this same
            // published source. A different accepted transport action cannot.
            let queued_same_source = snapshot.seek_action.is_some()
                && queue.iter().any(|(action, queued)| {
                    *action == latest
                        && match queued {
                            Command::Seek {
                                track: t,
                                generation: g,
                                source_session: s,
                                ..
                            } => (*t, *g, *s) == (track, generation, session),
                            _ => false,
                        }
                });
            if (snapshot.seek_action != Some(latest) && !queued_same_source)
                || snapshot.playback.as_ref().is_none_or(|p| {
                    !seek_is_current(p, snapshot.playing, track, generation, session, true)
                })
            {
                return Err(CommandAdmission::Superseded);
            }
        }
        let replacement = queue.iter().position(|(_, old)| command.coalesces(old));
        if replacement.is_none() && queue.len() == ACTION_CAPACITY {
            return Err(CommandAdmission::Full);
        }
        let action = if command.fences_playback() || matches!(command, Command::Queue(_)) {
            let next = self.shared.next_command_locked(&queue)?;
            if command.fences_playback() {
                self.shared.fence_active_boundary_locked(&queue);
                self.shared.latest_action.store(next, Ordering::Release);
            }
            next
        } else {
            0
        };
        // Every fallible admission step precedes removal of an accepted intent.
        // In particular, exhausted action IDs must preserve a coalesced command.
        if let Some(index) = replacement {
            queue.remove(index);
        }
        if command.affects_live_eq() {
            self.shared.eq_live_fence.invalidate();
        }
        queue.push_back((action, command));
        #[cfg(test)]
        self.shared.eq_probe_epoch.fetch_add(1, Ordering::AcqRel);
        self.shared.wake.notify_one();
        Ok(action)
    }
    /// Arc<Page> clones retain the original shared reservation until the final
    /// UI/backend owner drops it; no page strings are cloned by this API.
    pub fn snapshot(&self) -> Option<ApplicationSnapshot> {
        let mut snapshot = self.shared.snapshot.try_lock().ok()?.clone();
        // New input may fence a published source before the original owner has
        // consumed that input. An old rail must not cancel that newer action.
        let latest_action = self.shared.latest_action.load(Ordering::Acquire);
        if snapshot.seek_action != Some(latest_action) {
            snapshot.seek_action = None;
            if let Some(playback) = snapshot.playback.as_mut() {
                playback.seek_available = false;
            }
        }
        if snapshot.audio.apply_target.is_some_and(|target| {
            target.transport_action != latest_action
        }) {
            snapshot.audio.apply_target = None;
        }
        if snapshot.eq.apply_target.is_some_and(|target| {
            target.transport_action != latest_action
        }) {
            snapshot.eq.apply_target = None;
        }
        // Save admission can seal the mailbox before the owner publishes again.
        // An old cached UI snapshot must not claim fresh action currency then.
        let current = self
            .shared
            .collections
            .try_lock()
            .ok()?
            .field_proof_current(snapshot.fields.action_proof);
        if !current {
            snapshot.fields.action_proof = None;
        }
        Some(snapshot)
    }
    #[cfg(test)]
    pub(crate) fn test_field_mirror_gate(
        &self,
    ) -> Option<Arc<crate::playback::device::DeviceTestGate>> {
        self.shared.field_mirror_test_gate.get().cloned()
    }
    #[cfg(test)]
    pub(crate) fn test_prepared_command_gate(
        &self,
    ) -> Arc<crate::playback::device::DeviceTestGate> {
        self.shared.prepared_command_test_gate.clone()
    }
    pub fn request_close(&self) {
        self.shared.close_active_boundary();
        self.shared.eq_live_fence.invalidate();
        #[cfg(test)]
        self.shared.eq_probe_epoch.fetch_add(1, Ordering::AcqRel);
        self.shared.wake.notify_one();
    }
    pub fn is_finished(&self) -> bool {
        self.owner.lock().unwrap_or_else(|e|e.into_inner()).0.as_ref().is_none_or(JoinHandle::is_finished)
    }
    fn join_original_owner(&self,wait:bool)->Result<bool,ApplicationCloseError>{
        let mut owner=self.owner.lock().unwrap_or_else(|e|e.into_inner());
        if !wait && owner.0.as_ref().is_some_and(|owner|!owner.is_finished()){return Ok(false);}
        if let Some(thread)=owner.0.take(){owner.1|=thread.join().is_err();}
        if owner.1 {Err(ApplicationCloseError::WorkerPanicked)}else{Ok(true)}
    }
    /// Committed Windows session end may still retain frontend callbacks. Join
    /// the completed original worker without requiring replacement Rc owners.
    /// Failure is sticky and remains visible to the normal final join too.
    pub fn join_finished_owner(&self)->Result<bool,ApplicationCloseError>{
        if !self.join_original_owner(false)? {return Ok(false);}
        self.shutdown_result()?;Ok(true)
    }
    /// The frontend calls this only after is_finished; Drop remains a joining
    /// safety net rather than permitting detached ownership on premature exit.
    pub fn join(self) -> Result<(), ApplicationCloseError> {
        self.request_close();
        self.join_original_owner(true)?;
        self.shutdown_result()
    }
    fn shutdown_result(&self)->Result<(),ApplicationCloseError>{
        let view = self
            .shared
            .snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        match &view.shutdown_error {
            Some(error) => Err(ApplicationCloseError::Shutdown(error.clone())),
            None => Ok(()),
        }
    }
}
impl Drop for Application {
    fn drop(&mut self) {
        self.request_close();
        let _=self.join_original_owner(true);
    }
}
#[cfg(test)]
mod committed_session_join_tests {
    use super::*;
    use std::{cell::Cell,rc::Rc,time::Instant};
    #[test]
    fn committed_session_joins_real_application_before_callback_returns_and_cancel_keeps_it_running(){
        use windows_sys::Win32::UI::WindowsAndMessaging::{WM_QUERYENDSESSION,WM_ENDSESSION};
        let sandbox=crate::test_support::Sandbox::new("committed-session-original-join");
        let app=Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
        let deadline=Instant::now()+Duration::from_secs(15);
        loop {
            if let Some(snapshot)=app.snapshot(){if snapshot.state==ApplicationState::Ready{break;}assert_ne!(snapshot.state,ApplicationState::Error,"{:?}",snapshot.error);}
            assert!(Instant::now()<deadline);thread::sleep(Duration::from_millis(5));
        }
        assert!(!app.join_finished_owner().unwrap());
        let session=crate::session_end::SessionEnd::default();let joined=Rc::new(Cell::new(false));
        let original=app.clone();let complete=joined.clone();
        session.set_handler(move||{
            original.request_close();
            while !original.is_finished(){assert!(Instant::now()<deadline);thread::sleep(Duration::from_millis(5));}
            assert!(original.join_finished_owner().unwrap());
            assert!(original.owner.lock().unwrap().0.is_none());complete.set(true);
        });
        assert_eq!(session.message(WM_QUERYENDSESSION,0),Some(1));
        session.message(WM_ENDSESSION,0);assert!(!joined.get());assert!(!app.is_finished());
        session.message(WM_ENDSESSION,1);assert!(joined.get());
        session.clear();let app=Rc::try_unwrap(app).ok().unwrap();app.join().unwrap();
    }
}
struct PrepareJob {
    epoch: u64,
    revision: u64,
    source: LibrarySource,
    cancel: Arc<AtomicBool>,
    seek_probe: Option<Arc<crate::playback::session::probe::Client>>,
}
#[derive(Default)]
struct PreparedLabels {
    title: Arc<str>,
    artist: Arc<str>,
    seek: Option<crate::playback::session::probe::Qualification>,
}
struct Prepared {
    epoch: u64,
    revision: u64,
    result: Result<(LibrarySource, DecoderFormat, std::fs::File, PreparedLabels), &'static str>,
}
struct Preparation {
    jobs: Option<SyncSender<PrepareJob>>,
    results: Arc<Mutex<Option<Prepared>>>,
    owner: Option<JoinHandle<()>>,
    cancel: Option<Arc<AtomicBool>>,
    #[cfg(test)]
    panic_next: Arc<AtomicBool>,
    #[cfg(test)]
    exit_gate: Arc<crate::playback::device::DeviceTestGate>,
    #[cfg(test)]
    panic_on_exit: Arc<AtomicBool>,
}
impl Preparation {
    fn new() -> io::Result<Self> {
        let (jobs, rx) = mpsc::sync_channel::<PrepareJob>(1);
        let results = Arc::new(Mutex::new(None));
        let published = results.clone();
        #[cfg(test)]
        let panic_next = Arc::new(AtomicBool::new(false));
        #[cfg(test)]
        let worker_panic = panic_next.clone();
        #[cfg(test)]
        let exit_gate = Arc::<crate::playback::device::DeviceTestGate>::default();
        #[cfg(test)]
        let worker_exit_gate = exit_gate.clone();
        #[cfg(test)]
        let panic_on_exit = Arc::new(AtomicBool::new(false));
        #[cfg(test)]
        let worker_exit_panic = panic_on_exit.clone();
        let owner = thread::Builder::new()
            .name("kouphonic-source-check".into())
            .spawn(move || {
                while let Ok(job) = rx.recv() {
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        #[cfg(test)]
                        if worker_panic.swap(false, Ordering::AcqRel) {
                            panic!("injected source-check panic");
                        }
                        let (format, pin, mut labels) = prepare(&job.source, &job.cancel)?;
                        if let Some(probe) = &job.seek_probe {
                            let observation = import_source::identify(&job.source.path)
                                .map_err(|_| "Selected source changed during seek qualification.")?;
                            let qualification = probe.qualify_seek(&observation, &job.cancel)
                                .map_err(|_| "Fresh source seek qualification refused or was cancelled.")?;
                            if !probe.accepts_seek(&qualification, &job.source.technical) {
                                return Err("Fresh source does not support exact resume.");
                            }
                            labels.seek = Some(qualification);
                        }
                        Ok((format, pin, labels))
                    }))
                    .unwrap_or(Err(
                        "Source check failed unexpectedly; playback was not started.",
                    ))
                    .map(|(format, pin, labels)| (job.source, format, pin, labels));
                    // At most one result. Superseded results need no delivery and
                    // sender never waits on an abandoned frontend or closing owner.
                    if !job.cancel.load(Ordering::Acquire) {
                        *published.lock().unwrap_or_else(|e| e.into_inner()) = Some(Prepared {
                            epoch: job.epoch,
                            revision: job.revision,
                            result,
                        });
                    }
                }
                #[cfg(test)]
                {
                    worker_exit_gate.pass();
                    assert!(
                        !worker_exit_panic.load(Ordering::Acquire),
                        "injected source-check exit panic"
                    );
                }
            })?;
        Ok(Self {
            jobs: Some(jobs),
            results,
            owner: Some(owner),
            cancel: None,
            #[cfg(test)]
            panic_next,
            #[cfg(test)]
            exit_gate,
            #[cfg(test)]
            panic_on_exit,
        })
    }
    fn cancel(&mut self) {
        if let Some(cancel) = self.cancel.take() {
            cancel.store(true, Ordering::Release);
        }
    }
    fn submit(
        &mut self,
        epoch: u64,
        revision: u64,
        source: LibrarySource,
    ) -> Result<(), &'static str> {
        self.submit_qualified(epoch,revision,source,None)
    }
    fn submit_qualified(
        &mut self,epoch:u64,revision:u64,source:LibrarySource,
        seek_probe:Option<Arc<crate::playback::session::probe::Client>>,
    )->Result<(),&'static str>{
        self.cancel();
        let cancel = Arc::new(AtomicBool::new(false));
        let job = PrepareJob {
            epoch,
            revision,
            source,
            cancel: cancel.clone(),
            seek_probe,
        };
        self.jobs
            .as_ref()
            .ok_or("Source worker is closed.")?
            .try_send(job)
            .map_err(|_| "Source worker is still cancelling; press Play again.")?;
        self.cancel = Some(cancel);
        Ok(())
    }
}
impl Drop for Preparation {
    fn drop(&mut self) {
        self.cancel();
        self.jobs.take();
        if let Some(owner) = self.owner.take() {
            let _ = owner.join();
        }
    }
}
fn prepare(
    source: &LibrarySource,
    cancel: &AtomicBool,
) -> Result<(DecoderFormat, std::fs::File, PreparedLabels), &'static str> {
    if cancel.load(Ordering::Acquire) {
        return Err("Source check cancelled.");
    }
    let identified =
        import_source::identify(&source.path).map_err(|_| "Selected source is unavailable.")?;
    if identified.path_key != source.path_key
        || identified.size != source.file_bytes
        || identified.mtime_ns != source.modified_ns
    {
        return Err("Selected source changed; import it again.");
    }
    // Retain a read-only deny-write/delete handle through decoder admission and
    // the selected session. Do not discard checked identity before reopening.
    let pin = import_source::open_verified(&identified)
        .map_err(|_| "Selected source changed or is unavailable.")?;
    if !source.technical.matches(&identified) || source.technical.validate().is_err() {
        return Err("Selected source facts changed; import it again.");
    }
    let bits = match source.technical.stream.native {
        crate::metadata::technical::Native::Integer { valid_bits, .. } => u16::from(valid_bits),
        crate::metadata::technical::Native::F32 => 32,
        crate::metadata::technical::Native::F64 => 64,
    };
    Ok((
        DecoderFormat {
            sample_rate: source.sample_rate,
            channels: source.channels,
            bits_per_sample: bits,
            total_frames: source.duration_frames.unwrap_or(0),
        },
        pin,
        PreparedLabels {
            title: source.title.clone(),
            artist: source.artist.clone(),
            seek: None,
        },
    ))
}
struct PendingSource {
    epoch: u64,
    request: u64,
    track: TrackId,
    query: Query,
}
struct PendingNavigation {
    epoch: u64,
    request: u64,
    direction: Navigation,
}
struct PendingSuccessor {
    action: u64,
    epoch: u64,
    request: u64,
    track: Option<TrackId>,
    retry: bool,
}
struct SuccessorProjection {
    action: u64,
    epoch: u64,
    session: u64,
    source: LibrarySource,
    format: DecoderFormat,
    pin: std::fs::File,
}
/// Desired user intent, independent of output setup/retirement and source target.
/// Only an accepted explicit Play/Resume changes Paused to Playing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum PlaybackIntent {
    #[default]
    Paused,
    Playing,
}
/// The output generation admitted by one current application operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PlaybackOperation {
    epoch: u64,
    generation: u64,
}
/// One coalesced, source-stamped seek. Its target cannot be reinterpreted using
/// a successor which the device consumes while the old output is halting.
struct PendingSeek {
    epoch: u64,
    track: TrackId,
    session: u64,
    frame: u64,
    resume: bool,
}
/// Bounded lifetime evidence from failed joins, independent of the live owner.
/// Keep the first exact result and the first origin of each known failure class.
#[derive(Default)]
struct PlaybackJoinFailures {
    first: Option<(u64, DeviceControlError)>,
    panic_generation: Option<u64>,
    teardown: Option<(u64, DeviceTeardownFailure)>,
}
impl PlaybackJoinFailures {
    fn record(
        &mut self,
        generation: u64,
        error: DeviceControlError,
        teardown: Option<DeviceTeardownFailure>,
    ) {
        // A Stop/Pause/replacement command can advance the public control
        // generation while the old output is retiring. Attribute its failure
        // to the stream that actually owned the failed native resources.
        let generation = teardown.map_or(generation, |failure| failure.stream_generation);
        if matches!(error, DeviceControlError::WorkerPanicked)
            || matches!(&error, DeviceControlError::Retirement(report)
                if matches!(report.decoder, Some(crate::playback::session::Fault::DecoderPanicked))
                    || report.output.as_ref().is_some_and(|f| matches!(f.primary, crate::playback::session::Fault::OutputPanicked)))
        {
            self.panic_generation.get_or_insert(generation);
        }
        let teardown = teardown.or(match &error {
            DeviceControlError::Teardown(failure) => Some(*failure),
            _ => None,
        });
        if let Some(failure) = teardown {
            self.teardown.get_or_insert((generation, failure));
        }
        self.first.get_or_insert((generation, error));
    }
    fn describe(&self) -> Option<String> {
        let (generation, error) = self.first.as_ref()?;
        let mut description = String::new();
        // Panic has diagnostic precedence, but never hides published teardown.
        if let Some(generation) = self.panic_generation {
            description = format!("WorkerPanicked during owner join (generation {generation})");
        }
        if let Some((generation, failure)) = self.teardown {
            if !description.is_empty() {
                description.push_str("; ");
            }
            description.push_str(&format!("Teardown during owner join (generation {generation}), stream {}: halt={:?}, clock={:?}, close={:?}", failure.stream_generation, failure.halt_error, failure.clock_error, failure.close_error));
        }
        if description.is_empty() {
            description = format!("Owner join failed (generation {generation}): {error}");
        }
        Some(description)
    }
}
struct RetiringPlayback {
    generation: u64,
    playback: DevicePlayback,
}
struct Owner {
    queues: queues::Runtime,
    shared: Arc<Shared>,
    library: LibraryWorker,
    audio_engine: crate::playback::app_engine::Engine,
    audio_capture: Option<(u64, settings::audio::AudioCapture)>,
    automatic_settings: Option<settings::audio::AudioSettings>,
    successor: Option<PendingSuccessor>,
    successor_projection: Option<SuccessorProjection>,
    pending_seek: Option<PendingSeek>,
    playback_intent: PlaybackIntent,
    playback_operation: Option<PlaybackOperation>,
    terminal_generation: u64,
    preparation: Preparation,
    playback: Option<DevicePlayback>,
    retiring: Option<RetiringPlayback>,
    pending_start: Option<Prepared>,
    engine_format: Option<NativeFormat>,
    #[cfg(any(test, feature = "application-integration-controls"))]
    playback_factory: Option<PlaybackFactory>,
    view: ApplicationSnapshot,
    query: Query,
    token: QueryToken,
    frozen: Option<(Query, Anchor)>,
    selected_query: Option<Query>,
    epoch: u64,
    action: u64,
    request: u64,
    source: Option<PendingSource>,
    navigation: Option<PendingNavigation>,
    source_retry: bool,
    nav_retry: bool,
    page_retry: bool,
    viewport: Option<[u64; 2]>,
    viewport_inflight: Option<PageRequest>,
    count_retry: bool,
    settled_count: Option<PageStamp>,
    count_reuse: Option<crate::worker::SettledCount>,
    eof_generation: Option<u64>,
    selected_source: Option<(LibrarySource, DecoderFormat, std::fs::File)>,
    artwork_serial: u64,
    failure_seen: Option<(u64, DeviceFailure, Option<Arc<str>>)>,
    // Non-owning identity of our bounded raw terminal projection. A friendly
    // late upgrade may retire precisely this message, never another failure.
    terminal_error_projection: Option<(u64, std::sync::Weak<str>)>,
    teardown_seen: Option<DeviceTeardownFailure>,
    playback_join_failures: PlaybackJoinFailures,
    paths: AppPaths,
    installation: Arc<InstallationGuard>,
    maintenance: Option<PendingMaintenance>,
    sources_dirty: bool,
    source_window_waiting: Option<crate::source_viewport::Request>,
    source_confirm_waiting: Option<u64>,
    metadata: metadata_ui::MetadataRuntime,
    settings_writer: settings_writer::SettingsRuntime,
    eq_runtime: eq::Runtime,
    processing_resource_owners: playback_resource_accounting::RetainedOwners,
    lyrics: lyrics::Runtime,
}
impl Drop for Owner {
    fn drop(&mut self) {
        // Seal admission before terminal publication/unwind joins. A ticket
        // admitted just before this fence is covered by the published horizon.
        self.shared.closing.store(true, Ordering::Release);
        // Panic/unwind must signal every live owner before field destruction
        // enters any potentially stalled importer/source/decoder join.
        if let Some(playback) = &mut self.playback {
            playback.request_close();
        }
        if let Some(retiring) = &mut self.retiring {
            retiring.playback.request_close();
        }
        self.lyrics.cancel();
        self.library.request_shutdown();
        self.audio_engine.request_close();
        self.preparation.cancel();
        self.preparation.jobs.take();
        if self.view.state != ApplicationState::Closed {
            self.view.state = ApplicationState::Closing;
            self.view.page = None;
            // An admitted durable Save also survives this unwind/fallback path.
            // Signal the other owners first, then observe and join its writer.
            self.lyrics.join();
            self.close_eq_operations();
            self.close_metadata_saves();
            self.refresh_playback_snapshot();
            self.observe_closing_progress();
            self.view.error = self
                .view
                .shutdown_error
                .clone()
                .or_else(|| Some("Application worker is closing its owned workers.".into()));
            self.publish();
        }
    }
}
fn run(
    shared: Arc<Shared>,
    paths: Option<AppPaths>,
    installation: Option<Arc<InstallationGuard>>,
    #[cfg(any(test, feature = "application-integration-controls"))] factory: Option<PlaybackFactory>,
    #[cfg(test)] startup: Option<Arc<startup_probe::Scenario>>,
) {
    let initialized = (|| -> Result<Owner, Box<dyn std::error::Error>> {
        let paths = match paths {
            Some(paths) => paths,
            None => AppPaths::from_current_exe_for_startup()?,
        };
        let installation = match installation {
            Some(installation) if installation.covers(&paths) => installation,
            Some(_) => return Err("Installation ownership does not cover application paths.".into()),
            None => Arc::new(InstallationGuard::acquire(&paths)?),
        };
        paths.ensure_directories()?;
        // Restore app gain only. Startup never prepares or starts a source.
        let settings = settings::load_settings_owned(&paths, &installation)?;
        // Presentation is available before slow library admission, with the same
        // installation ownership and no second reader on the UI thread.
        {
            let mut snapshot = shared.snapshot.lock().unwrap_or_else(|e| e.into_inner());
            snapshot.window_geometry = settings.window;
            snapshot.columns = settings.columns;
            snapshot.motion_speed = settings.motion_speed;
            snapshot.presentation = settings.presentation;
            snapshot.lyric_preferences = settings.lyrics;
            snapshot.metadata.saved = Arc::new(settings.metadata.clone());
            snapshot.audio.session = settings::audio::AudioSession::new(settings.audio)?;
            snapshot.eq = EqPresentation::new(settings.eq.clone());
            snapshot.presentation_ready = true;
        }
        let library = LibraryWorker::start_owned_cancellable(
            paths.clone(),
            installation.clone(),
            shared.closing.clone(),
        )?;
        #[cfg(test)]
        let _ = shared
            .field_mirror_test_gate
            .set(library.field_mirror_gate());
        shared
            .collections
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .artwork = Some(library.artwork_authority());
        // Cache admission precedes Ready and all queued application work. The
        // exclusively owned, charged Core then transfers to its UI worker.
        let mut artwork_core=crate::metadata::artwork::Core::presentations();
        let artwork_client=library.artwork_authority();
        if let Some(cache_paths)=artwork_client.cache_paths() {
            artwork_core.attach_disk_cache(cache_paths,settings.presentation.thumbnails,
                artwork_client.generation_clock().current(),artwork_client.cache_installation());
        }else{
            artwork_core.attach_unavailable_disk_cache(settings.presentation.thumbnails,
                artwork_client.generation_clock().current(),artwork_client.cache_installation(),
                "Thumbnail installation path exceeds its bounded metadata allowance; disk caching is unavailable");
        }
        if artwork_core.disk_needs_checkpoint() {
            let result=artwork_client.checkpoint_cache_invalidation(0,&crate::worker::artwork_authority::Cancellation::default())
                .map(|_|()).map_err(|e|e.to_string().chars().take(512).collect::<String>().into());
            artwork_core.disk_checkpoint_result(result);
        }
        *shared.prepared_artwork.lock().unwrap_or_else(|e|e.into_inner())=Some(artwork_core);
        let query = Query::new("", Direction::Ascending)?;
        let token = library.select_query(query.clone())?;
        let preparation = Preparation::new()?;
        let audio_engine = crate::playback::app_engine::start(
            library.playback_authority(),
            crate::playback::runtime::get(),
        )?;
        library
            .install_technical_probe(audio_engine.handle().probe())
            .map_err(|_| io::Error::other("Technical probe installation failed"))?;
        let mut owner = Owner {
            queues: Default::default(),
            shared: shared.clone(),
            library,
            audio_engine,
            audio_capture: None,
            automatic_settings: None,
            successor: None,
            successor_projection: None,
            pending_seek: None,
            playback_intent: PlaybackIntent::Paused,
            playback_operation: None,
            terminal_generation: 0,
            preparation,
            playback: None,
            retiring: None,
            pending_start: None,
            engine_format: None,
            #[cfg(any(test, feature = "application-integration-controls"))]
            playback_factory: factory,
            view: ApplicationSnapshot {
                state: ApplicationState::Ready,
                query_generation: 1,
                gain: f64::from(settings.volume_percent) / 100.0,
                window_geometry: settings.window,
                columns: settings.columns,
                motion_speed: settings.motion_speed,
                presentation: settings.presentation,
                lyric_preferences: settings.lyrics,
                metadata: MetadataPresentation {
                    saved: Arc::new(settings.metadata.clone()),
                    ..Default::default()
                },
                audio: AudioPresentation {
                    session: settings::audio::AudioSession::new(settings.audio)?,
                    ..Default::default()
                },
                presentation_ready: true,
                ..Default::default()
            },
            query,
            token,
            frozen: None,
            selected_query: None,
            epoch: 0,
            action: 0,
            request: 0,
            source: None,
            navigation: None,
            source_retry: false,
            nav_retry: false,
            page_retry: true,
            viewport: None,
            viewport_inflight: None,
            count_retry: true,
            settled_count: None,
            count_reuse: None,
            eof_generation: None,
            selected_source: None,
            artwork_serial: 0,
            failure_seen: None,
            terminal_error_projection: None,
            teardown_seen: None,
            playback_join_failures: PlaybackJoinFailures::default(),
            paths,
            installation,
            maintenance: None,
            sources_dirty: true,
            source_window_waiting: None,
            source_confirm_waiting: None,
            metadata: Default::default(),
            settings_writer: Default::default(),
            eq_runtime: Default::default(),
            processing_resource_owners: Default::default(),
            lyrics: Default::default(),
        };
        owner.initialize_eq_coordinator(settings.eq)?;
        owner
            .audio_engine
            .handle()
            .install_construction_gate(owner.eq_session_construction_gate())
            .map_err(|error| {
                io::Error::other(format!(
                    "Session construction admission setup failed: {error:?}"
                ))
            })?;
        owner.enable_queue_boundary_runtime();
        #[cfg(test)]
        {
            owner.eq_install_startup_scenario(startup);
        }
        Ok(owner)
    })();
    match initialized {
        Ok(mut owner) => {
            owner.publish();
            owner.run();
        }
        Err(error) => {
            let cancelled_start = shared.closing.load(Ordering::Acquire);
            shared.closing.store(true, Ordering::Release);
            eq::interrupt_unstarted(&shared);
            let mut terminal = ApplicationSnapshot::default();
            shared.retire_transport(&mut terminal);
            let mut snapshot = shared.snapshot.lock().unwrap_or_else(|e| e.into_inner());
            snapshot.transport_processed = terminal.transport_processed;
            snapshot.transport_ack = terminal.transport_ack;
            snapshot.transport_stoppable = false;
            snapshot.state = if cancelled_start {
                ApplicationState::Closed
            } else {
                ApplicationState::Error
            };
            // Storage error contains app-owned paths only, never selected media.
            let cancelled = cancelled_start
                && matches!(
                    error.downcast_ref::<crate::worker::LibraryError>(),
                    Some(crate::worker::LibraryError::Closed)
                );
            snapshot.error = if cancelled {
                None
            } else {
                Some(bounded_error(&error.to_string()))
            };
            if cancelled_start
                && matches!(
                    error.downcast_ref::<crate::worker::LibraryError>(),
                    Some(crate::worker::LibraryError::StartupCleanup(_))
                )
            {
                snapshot.shutdown_error = snapshot.error.clone();
            }
        }
    }
}
pub(crate) const DISPLAY_ERROR_BYTES: usize = 2048;
fn bounded_error(text: &str) -> Arc<str> {
    let mut end = text.len().min(DISPLAY_ERROR_BYTES);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].into()
}
fn apply_gain_preference(
    view: &mut ApplicationSnapshot,
    gain: f64,
    sequence: u64,
    apply: impl FnOnce(f64) -> Result<(), DeviceControlError>,
) -> Result<(), DeviceControlError> {
    // Preserve the accepted preference even if output control reports failure.
    view.gain = gain;
    view.gain_processed = sequence;
    apply(gain)
}
impl Owner {
    fn bind_playback_operation(&mut self, generation: u64) {
        self.playback_operation = Some(PlaybackOperation {
            epoch: self.epoch,
            generation,
        });
    }
    fn observe_playback_terminal(&mut self, snapshot: &DeviceSnapshot) {
        if !matches!(
            snapshot.state,
            DeviceState::Stopped
                | DeviceState::Paused
                | DeviceState::Ended
                | DeviceState::DeviceLost
                | DeviceState::Error
                | DeviceState::Closed
        ) || snapshot.generation <= self.terminal_generation
        {
            return;
        }
        // Facade generations come from its process-wide checked, non-wrapping
        // allocator. One watermark consumes repeated or reordered terminal
        // delivery, including events first observed after their operation retired.
        self.terminal_generation = snapshot.generation;
        if self.playback_operation
            == Some(PlaybackOperation {
                epoch: self.epoch,
                generation: snapshot.generation,
            })
            && snapshot.state == DeviceState::DeviceLost
        {
            self.playback_intent = PlaybackIntent::Paused;
        }
        // Other terminal states retain their established intent semantics.
        // Cleanup/join failures are handled separately and remain fail-closed.
    }
    fn reconcile_consumed_source(&mut self, snapshot: &DeviceSnapshot) {
        if self
            .successor_projection
            .as_ref()
            .is_some_and(|projection| projection.session == snapshot.source_session)
        {
            let projection = self.successor_projection.take().unwrap();
            self.queue_promoted(snapshot);
            let id = projection.source.anchor.id();
            if self.view.selected == self.view.playing {
                self.view.selected = Some(id);
            }
            self.view.playing = Some(id);
            self.view.playing_title = projection.source.title.clone();
            self.view.playing_artist = projection.source.artist.clone();
            if let Some((_, anchor)) = &mut self.frozen {
                *anchor = projection.source.anchor.clone();
            }
            self.selected_source = Some((projection.source, projection.format, projection.pin));
            self.artwork_committed();
            self.eof_generation = None;
        }
        if snapshot.output_stop_acknowledged
            && snapshot.worker_completed
            && self
                .successor_projection
                .as_ref()
                .is_some_and(|p| p.epoch != self.epoch)
        {
            // Only the final cursor can prove that the cancelled adjacent
            // source was not consumed. Earlier snapshots cannot retire it.
            self.successor_projection = None;
        }
    }
    fn observe_playback_snapshot(
        &mut self,
        snapshot: &DeviceSnapshot,
        description: Arc<str>,
        applied: Option<(u64, u64)>,
    ) {
        self.eq_observe_startup(snapshot);
        self.queue_observe(snapshot);
        self.reconcile_consumed_source(snapshot);
        self.queue_continuation_observe(snapshot);
        self.observe_playback_terminal(snapshot);
        self.view.audio.active_source = description;
        if let Some((generation, capture)) = self.audio_capture
            && applied == Some((generation, capture.settings().revision))
            && self.view.audio.session.acknowledge_applied(capture).is_ok()
        {
            self.audio_capture = None;
        }
        self.view.duration_frames = snapshot.duration_frames;
        self.view.sample_rate = snapshot.source_sample_rate;
        self.view.playback = Some(snapshot.clone());
    }
    fn refresh_playback_snapshot(&mut self) -> Option<DeviceSnapshot> {
        let (snapshot, description, applied) = self
            .playback
            .as_ref()
            .map(DevicePlayback::presentation)
            .or_else(|| self.retiring.as_ref().map(|p| p.playback.presentation()))?;
        self.observe_playback_snapshot(&snapshot, description, applied);
        self.eq_dispatch_lifecycle(self.playback.is_none());
        Some(snapshot)
    }
    fn output_control_settled(&self) -> bool {
        self.retiring.is_none()
            && (self.playback.is_none()
                || self
                    .view
                    .playback
                    .as_ref()
                    .is_some_and(|s| s.output_stop_acknowledged && s.worker_completed))
    }
    fn retry_seek(&mut self) {
        let Some(seek) = &self.pending_seek else {
            return;
        };
        if !self.output_control_settled() {
            return;
        }
        let Some(snapshot) = self.view.playback.as_ref() else {
            return;
        };
        if seek.epoch != self.epoch
            || self.view.playing != Some(seek.track)
            || snapshot.source_session != seek.session
        {
            self.pending_seek = None;
            self.playback_intent = PlaybackIntent::Paused;
            self.fail(
                "Seek superseded by the consumed track boundary; the current track remains paused.",
            );
            return;
        }
        if snapshot.failure.is_some() || snapshot.teardown_failure.is_some() {
            self.pending_seek = None;
            self.playback_intent = PlaybackIntent::Paused;
            return;
        }
        let registered = seek.resume && self.queue_requires_registered_seek();
        if registered && !self.queue_seek_ready() {
            return;
        }
        let seek = self.pending_seek.take().unwrap();
        let frame = snapshot
            .duration_frames
            .map_or(seek.frame, |total| seek.frame.min(total));
        let output_setup = if seek.resume {
            match self.eq_continuity_startup_setup() {
                Ok(setup) => setup,
                Err(error) => {
                    self.fail(&error.to_string());
                    return;
                }
            }
        } else {
            None
        };
        if registered {
            let captured = self.playback.as_ref().map_or(Ok(()), |playback| {
                output_setup.map_or(Ok(()), |setup| setup.capture(playback))
            });
            match captured.and_then(|()| self.queue_resume_seek(frame)) {
                Ok(generation) => {
                    self.lyrics.paused_position = None;
                    self.eq_startup_admitted(output_setup, generation);
                    self.bind_playback_operation(generation);
                }
                Err(error) => {
                    self.eq_startup_control_failed(output_setup);
                    self.fail(&error.to_string());
                }
            }
        } else if let Some(playback) = &mut self.playback {
            let result = output_setup
                .map_or(Ok(()), |setup| setup.capture(playback))
                .and_then(|()| playback.seek(frame))
                .and_then(|generation| {
                    if seek.resume {
                        playback.resume().map(|next| (next, true))
                    } else {
                        Ok((generation, false))
                    }
                });
            match result {
                Ok((generation, true)) => {
                    self.lyrics.paused_position = None;
                    self.eq_startup_admitted(output_setup, generation);
                    self.bind_playback_operation(generation);
                }
                Ok((generation, false)) => {
                    // This is the original facade's accepted logical paused position,
                    // qualified later by matching source/control and completed output retirement.
                    // It is not a decoder-position or physical-consumption receipt.
                    self.lyrics.paused_position = Some((seek.session, generation, frame));
                }
                Err(error) => {
                    self.eq_startup_control_failed(output_setup);
                    self.fail(&error.to_string());
                }
            }
        }
        self.refresh_playback_snapshot();
    }
    fn position_presentation(&self) -> PositionPresentation {
        let Some(snapshot) = self.view.playback.as_ref() else {
            return PositionPresentation::Effective;
        };
        if snapshot.requested_position_frames.is_none() {
            return PositionPresentation::Effective;
        }
        let settled = || {
            let (source, _, _) = self.selected_source.as_ref()?;
            if self.view.state != ApplicationState::Ready
                || self.view.library_failure.is_some()
                || self.shared.closing.load(Ordering::Acquire)
                || self.action != self.shared.latest_action.load(Ordering::Acquire)
                || self.pending_seek.is_some()
                || self.source.is_some()
                || self.retiring.is_some()
                || self.navigation.is_some()
                || self.pending_start.is_some()
                || self.view.playing != Some(source.anchor.id())
            {
                return None;
            }
            // The T2 guard authenticates this already reconciled observation;
            // it never polls or changes its paired source/consumed identity.
            let origin = self
                .playback
                .as_ref()?
                .settled_checkpoint_origin(snapshot)?;
            Some(PausedPosition {
                epoch: self.epoch,
                track: source.anchor.id(),
                origin,
            })
        };
        settled().map_or(
            PositionPresentation::Requested,
            PositionPresentation::SettledPaused,
        )
    }
    fn seek_projection_current(&self) -> bool {
        self.view.state == ApplicationState::Ready
            && self.view.library_failure.is_none()
            && !self.view.sources.removing
            && !self.shared.closing.load(Ordering::Acquire)
            && self.action == self.shared.latest_action.load(Ordering::Acquire)
            && self.playback.is_some()
            && self.source.is_none()
            && self.navigation.is_none()
            && self.retiring.is_none()
            && self.pending_start.is_none()
            && self.view.playback.as_ref().is_some_and(|p| {
                self.view.playing.is_some_and(|track| {
                    seek_is_current(
                        p,
                        self.view.playing,
                        track,
                        p.generation,
                        p.source_session,
                        true,
                    ) && self.queue_seek_projection_current(p)
                })
            })
    }
    fn artwork_committed(&mut self) {
        self.artwork_serial = self
            .artwork_serial
            .checked_add(1)
            .expect("Artwork display incarnation exhausted");
    }
    fn publish(&mut self) {
        #[cfg(feature = "application-integration-controls")]
        { self.view.eq.admitted_intent = self.eq_admitted_processing_intent(); }
        self.synchronize_playback_resource_owners();
        // Test-only copied state on the actual Application owner; the public
        // snapshot facade deliberately holds no DevicePlayback owner.
        #[cfg(test)]
        if std::env::var_os("KOUPHONIC_TRACE_STARTUP_CONTROL").as_deref()
            == Some(std::ffi::OsStr::new("1"))
        {
            static TRACE: std::sync::Mutex<(usize, String)> =
                std::sync::Mutex::new((0, String::new()));
            if let Ok(mut trace) = TRACE.try_lock() {
                if trace.0 < 32 {
                    let startup = self.playback.as_ref().and_then(|p| p.startup_diagnostic());
                    let line = format!(
                        "startup={startup:?}; eq_dsp={:?}; eq_audio_message={:?}; eq_operation={:?}; playback={:?}",
                        self.view.eq.dsp,
                        self.view.eq.audio_message,
                        self.view.eq.processing_operation,
                        self.view.playback
                    );
                    if line != trace.1 {
                        eprintln!(
                            "R104_STARTUP {}",
                            line.chars().take(16384).collect::<String>()
                        );
                        trace.0 += 1;
                        trace.1 = line;
                    }
                }
            }
        }
        if self.fields_frontend() {
            self.view.page = None;
            self.view.viewport_pages.clear();
        }
        self.reconcile_queue_display();
        self.reconcile_artist_role();
        self.view.artwork_generation = self.library.artwork_generation();
        let source = self.selected_source.as_ref().filter(|s| {
            self.view.state == ApplicationState::Ready
                && self.view.library_failure.is_none()
                && !self.shared.closing.load(Ordering::Acquire)
                && !self.view.sources.removing
                && self.view.playing == Some(s.0.anchor.id())
        });
        if let Some((source, _, _)) = source {
            let unchanged = self.view.artwork_target.as_ref().is_some_and(|t| {
                t.track == source.anchor.id()
                    && t.database == self.library.database_generation()
                    && t.incarnation == self.artwork_serial
                    && t.source.object_key == source.path_key
                    && t.source.size == source.file_bytes
                    && t.source.mtime_ns == source.modified_ns
            });
            if !unchanged {
                self.view.artwork_target =
                    Some(Arc::new(crate::metadata::artwork::DisplayTarget {
                        track: source.anchor.id(),
                        database: self.library.database_generation(),
                        incarnation: self.artwork_serial,
                        source: crate::metadata::artwork::SourceObservation {
                            object_key: source.path_key.clone(),
                            size: source.file_bytes,
                            mtime_ns: source.modified_ns,
                        },
                    }));
            }
        } else {
            self.view.artwork_target = None;
        }

        // Publish one already reconciled observation. A second facade poll here
        // could advance the consumed identity independently of cached UI facts.
        #[cfg(test)]
        {
            *self.shared.count_stamp.lock().unwrap() = self.settled_count;
            if self.view.state == ApplicationState::Closing {
                self.shared
                    .closing_publications
                    .fetch_add(1, Ordering::Release);
            }
        }
        let mut snapshot = ApplicationSnapshot {
            position_presentation: self.position_presentation(),
            transport_stoppable: self.transport_stoppable_with(|| {
                self.view.playback.as_ref().map(|snapshot| snapshot.state)
            }),
            transport_epoch: self.epoch,
            ..self.view.clone()
        };
        snapshot.queues.checkpoint_allows_play = self.queue_checkpoint_allows_play();
        let seek_current = self.seek_projection_current();
        snapshot.seek_action = seek_current.then_some(self.action);
        snapshot.audio.apply_target = self.queue_audio_apply_target();
        snapshot.eq.apply_target = self.queue_eq_apply_target();
        (snapshot.audio.applying_revision, snapshot.eq.applying_revision) =
            self.queue_applying_settings_revisions();
        if !seek_current {
            if let Some(playback) = snapshot.playback.as_mut() {
                playback.seek_available = false;
            }
        }
        if matches!(
            snapshot.state,
            ApplicationState::Error | ApplicationState::Closing | ApplicationState::Closed
        ) {
            self.shared.retire_transport(&mut snapshot);
        }
        *self
            .shared
            .snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = snapshot;
    }
    fn fail(&mut self, error: &str) {
        self.view.error = self
            .view
            .library_failure
            .clone()
            .or_else(|| Some(bounded_error(error)));
    }
    fn fail_shutdown(&mut self, phase: &str, error: &str) {
        // Four fixed shutdown phases, each capped before formatting. Retain
        // every failure without allowing later phases to overwrite the first.
        let mut end = error.len().min(384);
        while !error.is_char_boundary(end) {
            end -= 1;
        }
        let previous = self.view.shutdown_error.as_deref().unwrap_or("");
        let separator = if previous.is_empty() { "" } else { "; " };
        self.view.shutdown_error = Some(bounded_error(&format!(
            "{previous}{separator}{phase}: {}",
            &error[..end]
        )));
        self.view.error = self.view.shutdown_error.clone();
    }
    fn retire_output(&mut self, mut playback: DevicePlayback) {
        assert!(self.retiring.is_none(), "one retiring playback owner");
        let generation = playback.snapshot().generation;
        playback.request_close();
        let (snapshot, description, applied) = playback.presentation();
        self.observe_playback_snapshot(&snapshot, description, applied);
        self.retiring = Some(RetiringPlayback {
            generation,
            playback,
        });
    }
    fn poll_retirement(&mut self) {
        let Some(retiring) = &self.retiring else {
            return;
        };
        let finished = retiring.playback.workers_finished();
        let (snapshot, description, applied) = retiring.playback.presentation();
        self.observe_playback_snapshot(&snapshot, description, applied);
        self.observe_failure(&snapshot);
        self.view.playback = Some(snapshot);
        let eq_retirement = self.eq_dispatch_lifecycle(true);
        if !finished || eq_retirement == eq::EqDispatchStatus::Pending {
            return;
        }
        let retiring = self.retiring.take().unwrap();
        let (snapshot, result) = retiring.playback.join_with_snapshot();
        let teardown = snapshot.teardown_failure;
        self.reconcile_consumed_source(&snapshot);
        self.view.duration_frames = snapshot.duration_frames;
        self.view.sample_rate = snapshot.source_sample_rate;
        self.view.playback = Some(snapshot);
        if let Err(error) = result {
            self.playback_join_failures
                .record(retiring.generation, error, teardown);
            self.retire();
            self.playback_intent = PlaybackIntent::Paused;
            self.queue_control_state(crate::playback::device::DesiredState::Paused);
            self.fail(&self.playback_join_failures.describe().unwrap());
        } else if self.playback_join_failures.first.is_none()
            && eq_retirement != eq::EqDispatchStatus::Unsafe
        {
            self.view.playback = None;
        }
        if !self.shared.closing.load(Ordering::Acquire)
            && self.playback_join_failures.first.is_none()
            && !self.eq_lifecycle_failed()
            && let Some(prepared) = self.pending_start.take()
        {
            self.prepared(prepared);
        }
    }
    fn close_output(&mut self) {
        self.view.requested_format = None;
        self.selected_source = None;
        self.engine_format = None;
        self.failure_seen = None;
        if let Some(playback) = self.playback.take() {
            self.retire_output(playback);
        }
        self.poll_retirement();
    }
    fn output_teardown_unavailable(&mut self) -> bool {
        if let Some(failure) = self.playback_join_failures.describe() {
            self.fail(&format!(
                "{failure}. Close and restart before playing again."
            ));
            return true;
        }
        let failure = self
            .playback
            .as_ref()
            .and_then(|p| p.snapshot().teardown_failure)
            .or_else(|| self.view.playback.as_ref().and_then(|s| s.teardown_failure));
        if let Some(failure) = failure {
            let panicked = self
                .playback
                .as_ref()
                .map(|p| p.snapshot())
                .or_else(|| self.view.playback.clone())
                .is_some_and(|s| s.failure == Some(DeviceFailure::WorkerPanicked));
            let origin = if panicked {
                format!(
                    "WorkerPanicked (generation {}); ",
                    failure.stream_generation
                )
            } else {
                String::new()
            };
            self.fail(&format!("{origin}Output teardown failed for stream {}. Close and restart before playing again: {failure:?}", failure.stream_generation));
            true
        } else if self.eq_lifecycle_failed() {
            self.fail("Original output lifecycle cleanup is unconfirmed; close and restart before playing again.");
            true
        } else {
            false
        }
    }
    fn retire(&mut self) {
        self.refresh_playback_snapshot();
        self.successor = None;
        // Cancel future work, but retain the one adjacent source until the
        // final output cursor chooses A or B. Submitted B cannot be recalled.
        self.pending_seek = None;
        self.audio_capture = None;
        self.automatic_settings = None;
        self.epoch = self.epoch.saturating_add(1);
        self.playback_operation = None;
        self.source = None;
        self.pending_start = None;
        self.navigation = None;
        self.source_retry = false;
        self.nav_retry = false;
        self.preparation.cancel();
        if self.library.status() == WorkerStatus::Running
            && let Err(error) = self.library.retire_navigation()
        {
            self.fail(&error.to_string());
        }
    }
    fn next_request(&mut self) -> u64 {
        self.request = self
            .request
            .checked_add(1)
            .expect("Application request identity exhausted");
        self.request
    }
    fn stop(&mut self) -> bool {
        if let Some(playback) = &mut self.playback
            && let Err(error) = playback.stop()
        {
            self.fail(&error.to_string());
            return false;
        }
        self.eq_discard_paused();
        true
    }
    fn resolve(&mut self, track: TrackId) {
        let request = self.next_request();
        let query = self
            .frozen
            .as_ref()
            .map(|(query, _)| query.clone())
            .or_else(|| self.selected_query.clone())
            .unwrap_or_else(|| self.query.clone());
        self.source = Some(PendingSource {
            epoch: self.epoch,
            request,
            track,
            query,
        });
        self.source_retry = true;
    }
    fn navigate(&mut self, direction: Navigation) {
        self.queue_navigate(direction);
    }
    fn refresh_page(&mut self) {
        if self.fields_frontend() {
            self.view.page = None;
            self.view.viewport_pages.clear();
            self.page_retry = false;
            self.count_retry = false;
            return;
        }
        self.refresh_page_with_count(None);
    }
    fn refresh_page_with_count(&mut self, reuse: Option<crate::worker::SettledCount>) {
        self.settled_count = None;
        self.count_reuse = None;
        if !self.reset_page_scope() {
            return;
        }
        self.view.page = None;
        self.view.viewport_pages.clear();
        self.viewport_inflight = None;
        match self.library.select_query(self.query.clone()) {
            Ok(token) => {
                self.view.query_generation = token.generation();
                self.token = token;
                self.page_retry = true;
                self.count_retry = true;
                self.count_reuse = reuse;
            }
            Err(error) => self.fail(&error.to_string()),
        }
    }
    fn replace_query(&mut self, query: Query) {
        let reuse = self
            .settled_count
            .filter(|stamp| {
                self.view.state == ApplicationState::Ready
                    && self.view.library_failure.is_none()
                    && self.query.search() == query.search()
                    && stamp.query_generation == self.token.generation()
                    && stamp.db_generation == self.library.database_generation()
            })
            .map(|stamp| crate::worker::SettledCount {
                db_generation: stamp.db_generation,
                count: self.view.count,
            });
        self.query = query;
        self.view.page_offset = 0;
        // A new filter/order starts at the top before the frontend's next poll.
        // Keep viewport mode, but do not fetch its old deep offset under the
        // new query. Database/import refreshes still preserve their viewport.
        self.viewport = self.viewport.map(|_| [0, MAX_PAGE_ROWS as u64]);
        self.refresh_page_with_count(reuse);
    }
    fn publish_count(&mut self, query_generation: u64, db_generation: u64, count: u64) {
        if query_generation != self.token.generation() {
            return;
        }
        self.settled_count = None;
        self.count_reuse = None;
        if self.view.library_failure.is_some()
            || self.view.state != ApplicationState::Ready
            || db_generation != self.library.database_generation()
        {
            return;
        }
        self.view.count = count;
        self.settled_count = Some(PageStamp {
            query_generation,
            db_generation,
        });
    }

    fn reset_page_scope(&mut self) -> bool {
        let Some(generation) = self.view.page_request_generation.checked_add(1) else {
            self.view.state = ApplicationState::Error;
            self.page_retry = false;
            self.fail(
                "Library page request generation exhausted. Close and restart the application.",
            );
            return false;
        };
        if self.view.page_failures.iter().flatten().any(|failure| {
            self.view
                .error
                .as_ref()
                .is_some_and(|error| Arc::ptr_eq(error, &failure.error))
        }) {
            self.view.error = None;
        }
        if let Err(error) = self.library.retire_pages() {
            self.view.state = ApplicationState::Error;
            self.page_retry = false;
            self.fail(&error.to_string());
            return false;
        }
        self.view.page_failures = [None, None];
        self.view.page_error_generation = None;
        self.view.page_request_generation = generation;
        true
    }
    fn page_request(&self, offset: u64) -> PageRequest {
        PageRequest {
            stamp: PageStamp {
                query_generation: self.token.generation(),
                db_generation: self.library.database_generation(),
            },
            offset,
            generation: self.view.page_request_generation,
            scope: self.library.page_scope(),
        }
    }
    fn page_failed(&self, offset: u64) -> bool {
        let request = self.page_request(offset);
        self.view.page_failures.iter().flatten().any(|failure| {
            failure.stamp == request.stamp
                && failure.offset == offset
                && failure.request_generation == request.generation
        })
    }
    fn finish_page(&mut self, stamp: PageStamp, offset: u64) -> Option<PageRequest> {
        let request = self
            .viewport_inflight
            .filter(|request| request.stamp == stamp && request.offset == offset)?;
        self.viewport_inflight = None;
        Some(request)
    }
    fn fail_page(&mut self, request: PageRequest, error: &str) {
        if request != self.page_request(request.offset) {
            return; // Obsolete viewport/query/database/retry errors are consumed only.
        }
        let slot = match self.viewport {
            Some(offsets) => offsets.iter().position(|offset| *offset == request.offset),
            None => (request.offset == self.view.page_offset).then_some(0),
        };
        if let Some(slot) = slot {
            let error = bounded_error(error);
            self.view.page_failures[slot] = Some(PageLoadFailure {
                stamp: request.stamp,
                offset: request.offset,
                request_generation: request.generation,
                error: error.clone(),
            });
            self.view.page_error_generation = Some(request.stamp.query_generation);
            self.view.error = Some(error);
        }
    }
    fn activation_is_current(&self, track: TrackId, stamp: PageStamp) -> bool {
        self.view.state == ApplicationState::Ready
            && self.library.status() == WorkerStatus::Running
            && !self.shared.closing.load(Ordering::Acquire)
            && stamp.query_generation == self.view.query_generation
            && stamp.db_generation == self.library.database_generation()
            && self
                .view
                .page
                .iter()
                .chain(self.view.viewport_pages.iter())
                .any(|page| {
                    page.stamp() == stamp && page.rows().iter().any(|row| row.id() == track)
                })
    }
    fn transport_stoppable_with(
        &self,
        playback_state: impl FnOnce() -> Option<DeviceState>,
    ) -> bool {
        if let Some(stoppable) = self.queue_stoppable() {
            return stoppable;
        }
        self.source.is_some()
            || self.pending_seek.is_some()
            || self.navigation.is_some()
            || self.pending_start.is_some()
            || (self.playback.is_some()
                && matches!(
                    playback_state(),
                    Some(DeviceState::Opening | DeviceState::Playing | DeviceState::Draining)
                ))
    }
    fn transport_stoppable(&self) -> bool {
        // Commands need fresh state; publication already carries one observation.
        // Keep the lazy read so pending intents still avoid a device snapshot.
        self.transport_stoppable_with(|| {
            self.playback
                .as_ref()
                .map(|playback| playback.snapshot().state)
        })
    }
    fn play_pause_intent(&mut self, pause: bool, expected_epoch: u64) {
        if pause {
            self.pause_outcome();
        } else if expected_epoch == self.epoch
            && !self.transport_stoppable()
            && self.retiring.is_none()
            && !self.playback.as_ref().is_some_and(|p| {
                matches!(
                    p.snapshot().state,
                    DeviceState::StoppingIO | DeviceState::Closing | DeviceState::Closed
                )
            })
        {
            self.play_selected();
        }
    }
    fn play_selected(&mut self) {
        self.play_selected_outcome();
    }
    fn play_selected_outcome(&mut self) -> TransportOutcome {
        self.queue_play()
    }
    fn process_command(&mut self, action: u64, command: Command) {
        self.refresh_playback_snapshot();
        let transport = command.fences_playback();
        if action != 0 && transport {
            self.action = action;
        }
        if let Command::Queue(command) = command {
            #[cfg(test)]
            if matches!(&command, QueueCommand::PreparedAction { .. }) {
                self.shared.prepared_command_test_gate.pass();
            }
            self.queue_command_at(QueueTicket(action), command);
            return;
        }
        let outcome = if let Command::TrackedPlayPause {
            pause,
            expected_epoch,
            predecessor,
        } = command
        {
            let guard = predecessor.map_or(expected_epoch == self.epoch, |ticket| {
                self.view.transport_ack.is_some_and(|ack| {
                    ack.ticket == ticket
                        && ack.outcome == TransportOutcome::Accepted
                        && ack.epoch == self.epoch
                })
            });
            self.tracked_play_pause(pause, guard)
        } else if let Command::TrackedMedia(command) = command {
            // Apply the same explicit Play/Pause/manual-navigation operations
            // in mailbox order. Queue Resume already retains desired state
            // across asynchronous output retirement and navigation.
            match command {
                MediaCommand::Pause => self.pause_outcome(),
                MediaCommand::Play if self.transport_stoppable() => TransportOutcome::Accepted,
                MediaCommand::Play => self.play_selected_outcome(),
                MediaCommand::Previous | MediaCommand::Next => {
                    self.command(if command == MediaCommand::Previous { Command::Previous } else { Command::Next });
                    // Preserve ordinary navigation's receipt semantics. This
                    // watermark is not evidence of asynchronous queue success.
                    TransportOutcome::Superseded
                }
            }
        } else if let Command::LyricSeek(cue) = command {
            if self.lyric_action_current(cue) {
                self.command(Command::LyricSeek(cue));
                TransportOutcome::Accepted
            } else {
                self.fail("The lyric line is no longer current. Select the current line again.");
                TransportOutcome::Rejected(TransportRejection::Stale)
            }
        } else {
            self.command(command);
            TransportOutcome::Superseded
        };
        if action != 0 && transport {
            self.view.transport_processed = action;
            self.view.transport_ack = Some(TransportAcknowledgment {
                ticket: TransportTicket(action),
                outcome,
                epoch: self.epoch,
            });
        }
    }
    fn pause_outcome(&mut self) -> TransportOutcome {
        self.playback_intent = PlaybackIntent::Paused;
        self.queue_checkpoint_later();
        self.eq_hold_paused_context();
        // Retirement observes the departing output first. Its last Playing
        // snapshot cannot set the intent a following Queue command inherits.
        self.retire();
        self.queue_control_state(crate::playback::device::DesiredState::Paused);
        if let Some(playback) = &mut self.playback
            && let Err(error) = playback.pause()
        {
            self.fail(&error.to_string());
            return TransportOutcome::Rejected(TransportRejection::Control);
        }
        TransportOutcome::Accepted
    }
    fn tracked_play_pause(&mut self, pause: bool, guard: bool) -> TransportOutcome {
        if self.shared.closing.load(Ordering::Acquire) {
            return TransportOutcome::Cancelled;
        }
        if pause {
            return self.pause_outcome();
        }
        if !guard {
            return TransportOutcome::Rejected(TransportRejection::Stale);
        }
        if self.library_playback_unavailable()
            || self.output_teardown_unavailable()
            || self.view.state != ApplicationState::Ready
            || self.retiring.is_some()
            || self.playback.as_ref().is_some_and(|p| {
                matches!(
                    p.snapshot().state,
                    DeviceState::StoppingIO | DeviceState::Closing | DeviceState::Closed
                )
            })
        {
            return TransportOutcome::Rejected(TransportRejection::Unavailable);
        }
        if self.view.selected.is_none() && self.view.queues.selected.is_none() {
            self.fail("Select a track before pressing Play.");
            return TransportOutcome::Rejected(TransportRejection::NoSelection);
        }
        if self.transport_stoppable() {
            return TransportOutcome::Rejected(TransportRejection::Stale);
        }
        self.play_selected_outcome()
    }
    fn command(&mut self, command: Command) {
        self.refresh_playback_snapshot();
        let mut lyric_frame = None;
        let command = match command {
            Command::LyricSeek(cue) => {
                if !self.lyric_action_current(cue) {
                    self.fail(
                        "The lyric line is no longer current. Select the current line again.",
                    );
                    return;
                }
                let Some(device) = self.view.playback.as_ref() else {
                    return;
                };
                lyric_frame = u64::try_from(
                    u128::from(cue.effective_ms) * u128::from(device.source_sample_rate) / 1000,
                )
                .ok();
                if lyric_frame.is_none() {
                    self.fail("Lyric time exceeds the source-frame range.");
                    return;
                }
                Command::Seek {
                    seconds: cue.effective_ms as f64 / 1000.0,
                    track: cue.document.track,
                    generation: cue.generation,
                    source_session: cue.document.source_session,
                }
            }
            other => other,
        };
        let selected_before = (self.view.selected, self.view.query_generation);
        if let Some(error) = self.library.try_terminal() {
            self.library_terminated(error);
        }
        if self.view.library_failure.is_some()
            && !matches!(
                command,
                Command::Row { .. }
                    | Command::Stop
                    | Command::PlayPause { .. }
                    | Command::Pause
                    | Command::Gain(_)
                    | Command::AdmittedGain { .. }
                    | Command::CancelImport
            )
        {
            return; // No library recovery, new playback or retry after termination.
        }
        if self.view.sources.removing
            && matches!(
                command,
                Command::Play | Command::Activate { .. } | Command::Seek { .. }
            )
        {
            return;
        }
        match command {
            Command::FieldFrontend => {self.settings_writer.field_mirror.frontend=true;self.view.page=None;self.view.viewport_pages.clear();self.viewport=None;self.page_retry=false;self.count_retry=false;},
            Command::FieldRow {ticket,track,projection} => {
                let outcome=if ticket.id!=self.shared.latest_row.load(Ordering::Acquire){RowOutcome::Superseded}else if self.view.state!=ApplicationState::Ready||self.view.sources.removing||!self.field_row_current(track,projection){RowOutcome::Rejected}else{self.view.selected=Some(track);RowOutcome::Accepted};
                if ticket.id==self.shared.latest_row.load(Ordering::Acquire){self.view.row_ack=Some(RowAcknowledgment{ticket,outcome});}
            },
            Command::LyricSeek(_) => unreachable!("lyric authority is checked before routing"),
            Command::Queue(command) => self.queue_command(command),
            Command::ListSources { after } => self.list_sources(after),
            Command::SourceWindow{request,retained} => {self.view.sources.authorities.retain(|(fetch,_)|retained.contains(&fetch.serial));self.source_window(request);},
            Command::SourceWindowConsumed{serial,retained} => {self.view.sources.windows.retain(|w|w.request.fetch.serial!=serial);self.view.sources.authorities.retain(|(fetch,_)|retained.contains(&fetch.serial));},
            Command::WindowSourceRemoval{action,path} => self.window_source_removal(action,path),
            Command::RequestSourceRemoval { id, page_request } => {
                self.request_source_removal(id, page_request)
            }
            Command::ConfirmSourceRemoval { token } => self.confirm_source_removal(token),
            Command::CancelSourceRemoval { token } => self.cancel_source_removal(token),
            Command::Row {
                ticket,
                track,
                stamp,
            } => {
                let outcome = if ticket.id != self.shared.latest_row.load(Ordering::Acquire)
                    || (ticket.activate
                        && ticket.transport_epoch
                            != self.shared.latest_action.load(Ordering::Acquire))
                    || self.shared.closing.load(Ordering::Acquire)
                {
                    RowOutcome::Superseded
                } else if self.view.sources.removing || !self.activation_is_current(track, stamp) {
                    RowOutcome::Rejected
                } else {
                    self.view.selected = Some(track);
                    self.selected_query = Some(self.query.clone());
                    if ticket.activate {
                        self.queue_activate(track);
                    }
                    RowOutcome::Accepted
                };
                // Never let an older completion overwrite the newest row slot.
                if ticket.id == self.shared.latest_row.load(Ordering::Acquire) {
                    self.view.row_ack = Some(RowAcknowledgment { ticket, outcome });
                }
            }
            Command::Query(query) => {
                self.replace_query(query);
            }
            Command::QueryRequest { query, request_id } => {
                self.replace_query(query);
                self.view.query_request_id = request_id;
            }
            Command::Page {
                offset,
                query_generation,
            } if query_generation == self.view.query_generation => {
                self.viewport = None;
                self.view.page_offset = offset;
                self.refresh_page();
            }
            Command::Viewport {
                offsets,
                query_generation,
            } if query_generation == self.view.query_generation => {
                if self.viewport != Some(offsets) && !self.reset_page_scope() {
                    return;
                }
                self.viewport = Some(offsets);
                self.page_retry = false;
                self.view.page_offset = offsets[0];
                if let Some(page) = self
                    .view
                    .page
                    .take()
                    .filter(|p| offsets.contains(&p.offset()))
                    && !self
                        .view
                        .viewport_pages
                        .iter()
                        .any(|p| p.offset() == page.offset())
                {
                    self.view.viewport_pages.push(page);
                }
                self.view
                    .viewport_pages
                    .retain(|p| offsets.contains(&p.offset()));
            }
            Command::RetryPages {
                query_generation,
                request_generation,
            } if query_generation == self.view.query_generation
                && request_generation == self.view.page_request_generation =>
            {
                if self.reset_page_scope() && self.viewport.is_none() {
                    self.page_retry = true;
                }
                // Keep an older in-flight call until its completion. Its old
                // scope cannot poison this explicit retry or create parallel work.
            }
            Command::SelectStamped { track, stamp } => {
                if self.activation_is_current(track, stamp) {
                    self.view.selected = Some(track);
                    self.selected_query = Some(self.query.clone());
                }
            }
            Command::Select {
                track,
                query_generation,
            } if query_generation == self.view.query_generation => {
                // Selection is accepted only from an admitted current page.
                if !self.view.page.as_ref().is_some_and(|page| {
                    page.stamp().db_generation == self.library.database_generation()
                        && page.rows().iter().any(|row| row.id() == track)
                }) {
                    return;
                }
                self.view.selected = Some(track);
                self.selected_query = Some(self.query.clone());
            }
            Command::Activate { track, stamp } => {
                // This check and selection/play intent run in one owner turn.
                // Later DB mutation is still fenced by source/preparation revision.
                if !self.activation_is_current(track, stamp) {
                    return;
                }
                self.view.selected = Some(track);
                self.selected_query = Some(self.query.clone());
                self.queue_activate(track);
            }
            Command::Play => self.play_selected(),
            Command::ApplyAudio(target) => self.queue_apply_settings(SettingsRestart::Audio(target)),
            Command::ApplyEq(target) => self.queue_apply_settings(SettingsRestart::Equalizer(target)),
            Command::PlayPause {
                pause,
                expected_epoch,
            } => self.play_pause_intent(pause, expected_epoch),
            Command::Pause => {
                self.pause_outcome();
            }
            Command::Stop => {
                self.queue_checkpoint_later();
                self.playback_intent = PlaybackIntent::Paused;
                self.retire();
                self.queue_control_state(crate::playback::device::DesiredState::Stopped);
                self.stop();
                let _=self.view.audio.session.stop();
            }
            Command::Previous => self.navigate(Navigation::Previous),
            Command::Next => self.navigate(Navigation::Next),
            Command::Seek {
                seconds,
                track,
                generation,
                source_session,
            } => {
                let Some(snapshot) = self.playback.as_ref().map(DevicePlayback::snapshot) else {
                    return;
                };
                if !seek_is_current(
                    &snapshot,
                    self.view.playing,
                    track,
                    generation,
                    source_session,
                    self.source.is_none() && self.navigation.is_none()
                        && self.queue_seek_projection_current(&snapshot),
                ) {
                    return;
                }
                let Some(frame) = lyric_frame.map(|frame|snapshot.duration_frames.map_or(frame,|total|frame.min(total))).or_else(||seek_source_frame(
                    seconds,
                    snapshot.source_sample_rate,
                    snapshot.duration_frames,
                )) else {
                    self.fail("Seek position is invalid or exceeds the source-frame range.");
                    return;
                };
                self.retain_queue_display_for_action();
                self.retire();
                if let Some(playback) = &mut self.playback
                    && let Err(error) = playback.pause()
                {
                    self.fail(&error.to_string());
                    return;
                }
                self.pending_seek = Some(PendingSeek {
                    epoch: self.epoch, track, session: source_session, frame,
                    resume: self.playback_intent == PlaybackIntent::Playing,
                });
                self.retry_seek();
            }
            command @ (Command::Gain(_) | Command::AdmittedGain { .. }) => {
                let (gain, sequence) = match command {
                    Command::Gain(gain) => (gain, self.view.gain_processed),
                    Command::AdmittedGain { gain, sequence } => (gain, sequence),
                    _ => unreachable!(),
                };
                let playback = self.playback.as_ref();
                if let Err(error) = apply_gain_preference(&mut self.view, gain, sequence, |gain| {
                    playback.map_or(Ok(()), |playback| playback.set_gain(gain))
                }) {
                    self.fail(&error.to_string());
                }
                // Final master publication has its own output-only admission;
                // processing the preference is not a successful audio write.
                let _ = self.eq_record_output_intent(gain, sequence);
            }
            Command::Mode(_) | Command::ExclusiveFormat(_) => self.fail("Edit Audio settings and Save; the next explicit Play or Resume captures the saved plan."),
            Command::Import(path) => {
                if let Err(error) = self.library.try_import_with_fields(
                    &path,
                    self.view
                        .metadata
                        .saved
                        .registry()
                        .expect("validated saved registry"),
                ) {
                    self.import_admission_error(error);
                }
            }
            Command::ImportSource { kind, path } => {
                if let Err(error) = self.library.try_import_source_with_fields(
                    kind,
                    &path,
                    self.view
                        .metadata
                        .saved
                        .registry()
                        .expect("validated saved registry"),
                ) {
                    self.import_admission_error(error);
                }
            }
            Command::CancelImport => {
                if !self.library.import_progress().metadata_refresh {
                    self.library.cancel_import();
                }
            }
            Command::LibraryRead(intent) => self.library_read_intent(intent),
            Command::RefreshMetadata { saved_revision } => self.refresh_metadata(saved_revision),
            Command::CancelMetadataRefresh { request_id } => self.cancel_metadata(request_id),
            Command::MetadataVisible(visible) => self.metadata_visible(visible),
            Command::MetadataCapture(target) => self.capture_metadata(target),
            Command::MetadataPage { next, request_id } => self.metadata_page(next, request_id),
            _ => (),
        }
        if selected_before != (self.view.selected, self.view.query_generation) {
            self.metadata_selection_changed();
        }
    }
    fn import_admission_error(&mut self, error: Admission) {
        if error == Admission::ImportBusy {
            self.fail(sources::IMPORT_BUSY_MESSAGE);
        } else {
            self.fail(&format!("Import could not start: {error:?}"));
        }
    }
    fn retries(&mut self) {
        self.refresh_playback_snapshot();
        self.retry_seek();
        if let Some(error) = self.library.try_terminal() {
            self.library_terminated(error);
        }
        if self.view.library_failure.is_some() {
            return;
        }
        if self.successor.as_ref().is_some_and(|next| next.retry)
            && !self.queue_successor_policy_current()
        {
            self.queue_discard_successor_speculation();
        }
        if let Some(next) = &mut self.successor
            && next.retry
            && next.epoch == self.epoch
        {
            let result = if let Some(track) = next.track {
                self.library
                    .try_source_ordered(track, self.query.column(), next.request)
            } else {
                Err(Admission::InvalidOffset)
            };
            match result {
                Ok(()) => next.retry = false,
                Err(Admission::QueueFull) => (),
                Err(error) => {
                    self.successor = None;
                    self.fail(&format!("Next source request failed: {error:?}"));
                }
            }
        }
        if self.maintenance.is_none()
            && let Some(request) = self.source_window_waiting.take()
        {
            self.source_window(request);
        }
        if self.maintenance.is_none()
            && let Some(token) = self.source_confirm_waiting.take()
        {
            self.confirm_source_removal(token);
        }
        if self.library.source_data_revision() != self.view.sources.data_revision {
            self.sources_dirty = true;
        }
        if self.sources_dirty && self.maintenance.is_none() {
            self.source_catalog();
        }
        if self.source_retry
            && let Some(source) = &self.source
        {
            match self.library.try_source_ordered(
                source.track,
                source.query.column(),
                source.request,
            ) {
                Ok(()) => self.source_retry = false,
                Err(Admission::QueueFull) => (),
                Err(error) => {
                    self.source = None;
                    self.source_retry = false;
                    self.fail(&format!("Source request failed: {error:?}"));
                }
            }
        }
        if self.nav_retry
            && self.output_control_settled()
            && let (Some(nav), Some((query, anchor))) = (&self.navigation, &self.frozen)
        {
            match self
                .library
                .try_neighbor(query, anchor, nav.direction, nav.request)
            {
                Ok(()) => self.nav_retry = false,
                Err(Admission::QueueFull) => (),
                Err(error) => {
                    self.navigation = None;
                    self.nav_retry = false;
                    self.fail(&format!("Navigation request failed: {error:?}"));
                }
            }
        }
        if self.view.state != ApplicationState::Ready {
            return;
        }
        if self.fields_frontend() {
            return;
        }
        if let Some(offsets) = self.viewport {
            self.page_retry = false;
            if self.viewport_inflight.is_none()
                && let Some(offset) = offsets.into_iter().find(|offset| {
                    !self.page_failed(*offset)
                        && !self
                            .view
                            .viewport_pages
                            .iter()
                            .any(|p| p.offset() == *offset)
                })
            {
                match self.library.try_page(&self.token, offset) {
                    Ok(()) => self.viewport_inflight = Some(self.page_request(offset)),
                    Err(Admission::QueueFull | Admission::PageBudgetExhausted) => (),
                    Err(error) => {
                        self.fail_page(
                            self.page_request(offset),
                            &format!("Viewport request failed: {error:?}"),
                        );
                    }
                }
            }
        }
        if self.page_retry && self.viewport_inflight.is_none() {
            match self.library.try_page(&self.token, self.view.page_offset) {
                Ok(()) => {
                    self.page_retry = false;
                    self.viewport_inflight = Some(self.page_request(self.view.page_offset));
                }
                Err(Admission::QueueFull | Admission::PageBudgetExhausted) => (),
                Err(error) => {
                    self.page_retry = false;
                    self.fail_page(
                        self.page_request(self.view.page_offset),
                        &format!("Page request failed: {error:?}"),
                    );
                }
            }
        }
        if self.count_retry {
            match self
                .library
                .try_count_reusing(&self.token, self.count_reuse)
            {
                Ok(()) => {
                    self.count_retry = false;
                    self.count_reuse = None;
                }
                Err(Admission::QueueFull) => (),
                Err(error) => {
                    self.count_retry = false;
                    self.count_reuse = None;
                    self.settled_count = None;
                    self.fail(&format!("Count request failed: {error:?}"));
                }
            }
        }
    }
    fn library_terminated(&mut self, error: Arc<str>) {
        if self.view.library_failure.is_some() {
            return;
        }
        self.maintenance = None;
        self.sources_dirty = false;
        self.view.sources.pending = false;
        self.view.sources.removing = false;
        if let Some(SourceRemovalProgress::Removing(request)) = self.view.sources.removal_progress {
            self.view.sources.removal_progress = Some(SourceRemovalProgress::Failed(request));
        }
        self.view.sources.confirmation = None;
        self.settled_count = None;
        self.count_reuse = None;
        // Retire original page scope before releasing the in-flight owner.
        if let Some(request) = self.viewport_inflight.take() {
            self.fail_page(request, &error);
        }
        self.retire();
        self.preparation
            .results
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        self.page_retry = false;
        self.count_retry = false;
        self.viewport = None;
        self.view.page = None;
        self.view.viewport_pages.clear();
        self.view.count = 0;
        self.view.selected = None;
        self.selected_query = None;
        self.frozen = None;
        self.view.library_failure = Some(error.clone());
        self.queue_library_failure(error.clone());
        self.retire_metadata_requests(&error);
        self.view.error = Some(error);
        self.view.state = ApplicationState::Error;
        // Stop the existing pinned session; its owner/pin still lives until
        // orderly close. No navigation, prepare, resume or autoplay follows.
        self.stop();
    }
    fn result(&mut self, result: LibraryResult) {
        if let LibraryResult::Terminated(error) = result {
            self.library_terminated(error);
            return;
        }
        if self.view.library_failure.is_some() {
            return;
        }
        let successor_request = match &result {
            LibraryResult::Source { request_id, .. }
            | LibraryResult::Neighbor { request_id, .. }
            | LibraryResult::Failure {
                request_id: Some(request_id),
                ..
            } => Some(*request_id),
            _ => None,
        };
        if self
            .successor
            .as_ref()
            .is_some_and(|next| successor_request == Some(next.request) && next.epoch == self.epoch)
            && !self.queue_successor_policy_current()
        {
            self.queue_discard_successor_speculation();
            return;
        }
        // An admitted frontend control fences a result even before the owner
        // drains that control; the next iteration performs its transition.
        if self.action != self.shared.latest_action.load(Ordering::Acquire)
            && matches!(
                result,
                LibraryResult::Source { .. }
                    | LibraryResult::Neighbor { .. }
                    | LibraryResult::NavigationRetired { .. }
                    | LibraryResult::Failure {
                        request_id: Some(_),
                        ..
                    }
            )
        {
            // The new command may ultimately be a no-op (same mode or rejected
            // stale selection). Retain bounded retry intent rather than losing
            // the only completion and stranding that otherwise valid request.
            let request = match &result {
                LibraryResult::Source { request_id, .. }
                | LibraryResult::Neighbor { request_id, .. }
                | LibraryResult::NavigationRetired { request_id, .. } => *request_id,
                LibraryResult::Failure {
                    request_id: Some(request),
                    ..
                } => *request,
                _ => unreachable!(),
            };
            if self.source.as_ref().is_some_and(|s| s.request == request) {
                self.source_retry = true;
                self.preparation.cancel();
            }
            if let Some(next) = &mut self.successor
                && next.request == request
            {
                next.retry = true;
            }
            if self
                .navigation
                .as_ref()
                .is_some_and(|n| n.request == request)
            {
                self.nav_retry = true;
            }
            return;
        }
        match result {
            LibraryResult::Neighbor {
                request_id, anchor, ..
            } if self
                .successor
                .as_ref()
                .is_some_and(|n| n.epoch == self.epoch && n.request == request_id) =>
            {
                if let Some(anchor) = anchor {
                    let request = self.next_request();
                    let next = self.successor.as_mut().unwrap();
                    next.track = Some(anchor.id());
                    next.request = request;
                    next.retry = true;
                } else {
                    if let Some(player) = &self.playback {
                        match player.queue_successor(None, 0, 0) {
                            Ok(_) => self.observe_successor_notification(),
                            Err(error) => self.fail(&error.to_string()),
                        }
                    }
                    self.successor = None;
                }
            }
            LibraryResult::Source {
                request_id,
                db_generation,
                source,
            } if self
                .successor
                .as_ref()
                .is_some_and(|n| n.epoch == self.epoch && n.request == request_id) =>
            {
                if let Some(source) = source {
                    if let Err(error) = self.preparation.submit(self.epoch, db_generation, source) {
                        self.fail(error);
                    }
                } else {
                    self.successor = None;
                    self.fail("Next source is missing; continuous transition interrupted.");
                    if let Some(player) = &mut self.playback {
                        let _ = player.pause();
                    }
                }
            }
            LibraryResult::Page(page)
                if page.stamp().query_generation == self.token.generation()
                    && page.stamp().db_generation == self.library.database_generation() =>
            {
                self.finish_page(page.stamp(), page.offset());
                if let Some(offsets) = self.viewport {
                    if offsets.contains(&page.offset()) {
                        self.view
                            .viewport_pages
                            .retain(|p| p.offset() != page.offset());
                        self.view.viewport_pages.push(page);
                    }
                } else {
                    self.view.page = Some(page);
                }
            }
            LibraryResult::PageRetired {
                stamp,
                offset,
                scope,
            } => {
                if self
                    .viewport_inflight
                    .is_some_and(|request| request.scope == scope)
                {
                    self.finish_page(stamp, offset);
                }
            }
            LibraryResult::PageFailure {
                stamp,
                offset,
                error,
            } => {
                if let Some(request) = self.finish_page(stamp, offset) {
                    self.fail_page(request, &error.to_string());
                }
            }
            LibraryResult::Count {
                query_generation,
                db_generation,
                count,
            } => self.publish_count(query_generation, db_generation, count),
            LibraryResult::Source {
                request_id,
                db_generation,
                source,
            } if self
                .source
                .as_ref()
                .is_some_and(|s| s.request == request_id && s.epoch == self.epoch) =>
            {
                if let Some(source) = source {
                    let probe=self.queue_needs_seek_qualification(&source).then(||self.audio_engine.handle().probe());
                    if let Err(error) = self.preparation.submit_qualified(self.epoch, db_generation, source,probe) {
                        self.source = None;
                        if !self.queue_source_failed(error) { self.fail(error); }
                    }
                } else {
                    self.source = None;
                    if !self.queue_source_failed("Selected library source is missing.") {
                        self.fail("Selected library source is missing.");
                    }
                }
            }
            LibraryResult::Neighbor {
                request_id, anchor, ..
            } if self
                .navigation
                .as_ref()
                .is_some_and(|n| n.request == request_id && n.epoch == self.epoch) =>
            {
                self.navigation = None;
                if let Some(anchor) = anchor {
                    self.resolve(anchor.id());
                }
                // navigate already issued Stop for this epoch, including a
                // boundary. No intervening start can precede this completion.
            }
            LibraryResult::NavigationRetired { request_id, .. } => {
                if let Some(next) = &mut self.successor
                    && next.request == request_id
                {
                    next.retry = true;
                }
                if self
                    .source
                    .as_ref()
                    .is_some_and(|s| s.request == request_id && s.epoch == self.epoch)
                {
                    self.source_retry = true;
                }
                if self
                    .navigation
                    .as_ref()
                    .is_some_and(|s| s.request == request_id && s.epoch == self.epoch)
                {
                    self.nav_retry = true;
                }
            }
            LibraryResult::Failure {
                request_id: Some(request),
                error,
                ..
            } => {
                if self
                    .successor
                    .as_ref()
                    .is_some_and(|next| next.request == request)
                {
                    self.successor = None;
                    if let Some(player) = &mut self.playback {
                        let _ = player.pause();
                    }
                    self.fail(&error.to_string());
                    return;
                }
                if self
                    .source
                    .as_ref()
                    .is_some_and(|s| s.request == request && s.epoch == self.epoch)
                    || self
                        .navigation
                        .as_ref()
                        .is_some_and(|s| s.request == request && s.epoch == self.epoch)
                {
                    let source_failed = self.source.as_ref().is_some_and(|s| s.request == request && s.epoch == self.epoch);
                    self.source = None;
                    self.navigation = None;
                    let message = error.to_string();
                    if !source_failed || !self.queue_source_failed(&message) {
                        self.fail(&message);
                    }
                }
            }
            LibraryResult::Failure {
                request_id: None,
                query_generation,
                error,
                ..
            } if query_generation == self.token.generation() => {
                self.settled_count = None;
                self.count_reuse = None;
                self.fail(&error.to_string());
            }
            _ => (),
        }
    }
    fn observe_successor_notification(&mut self) {
        if let Some(error) = self
            .playback
            .as_ref()
            .and_then(|player| player.successor_receipt())
            .and_then(|receipt| receipt.notification_error)
            && self.view.error.is_none()
        {
            // Accepted work remains owned/observed; this is not non-admission.
            // Preserve an earlier error and keep notification apart from output
            // and source retirement faults. Do not retry or discard its lease.
            self.fail(&format!(
                "Successor accepted; decoder notification failed: {error:?}"
            ));
        }
    }
    fn prepared(&mut self, prepared: Prepared) {
        if let Some(action) = self
            .successor
            .as_ref()
            .filter(|n| n.epoch == self.epoch && n.epoch == prepared.epoch)
            .map(|n| n.action)
            && self.source.is_none()
        {
            if !self.queue_successor_policy_current() {
                self.queue_discard_successor_speculation();
                return;
            }
            if self.shared.closing.load(Ordering::Acquire)
                || self.action != self.shared.latest_action.load(Ordering::Acquire)
            {
                return;
            }
            if prepared.revision != self.library.database_generation() {
                if let Some(next) = &mut self.successor {
                    next.retry = true;
                }
                return;
            }
            let prepared = match self.queue_boundary_prepared(prepared) {
                Ok(()) => return,
                Err(prepared) => prepared,
            };
            if self
                .playback
                .as_ref()
                .is_some_and(|player| player.handoff_interruption().is_some())
            {
                self.queue_restart_successor(action);
                return;
            }
            match prepared.result {
                Ok((source, format, pin, _labels)) => {
                    let drain = self.eq_successor_requires_drain();
                    let result = self
                        .playback
                        .as_ref()
                        .ok_or(DeviceControlError::NoSource)
                        .and_then(|player| {
                            if drain {
                                player.queue_successor_after_drain(
                                    &source,
                                    prepared.revision,
                                    self.view.query_generation,
                                )
                            } else {
                                player.queue_successor(
                                    Some(&source),
                                    prepared.revision,
                                    self.view.query_generation,
                                )
                            }
                        });
                    match result {
                        Ok(Some(session)) => {
                            self.successor_projection = Some(SuccessorProjection {
                                action,
                                epoch: self.epoch,
                                session,
                                source,
                                format,
                                pin,
                            });
                            self.observe_successor_notification();
                        }
                        Ok(None) => (),
                        Err(error) => self.fail(&error.to_string()),
                    }
                }
                Err(error) => {
                    self.fail(error);
                    if let Some(player) = &mut self.playback {
                        let _ = player.pause();
                    }
                }
            }
            self.successor = None;
            return;
        }
        self.queue_prepared(prepared);
    }
    fn observe_closing_progress(&mut self) {
        self.view.import = self.library.import_progress();
        self.observe_metadata_refresh();
    }
    fn run(&mut self) {
        while !self.shared.closing.load(Ordering::Acquire) {
            #[cfg(test)]
            let turn_begin = std::time::Instant::now();
            if let Some(error) = self.library.try_terminal() {
                self.library_terminated(error);
            }
            // Drain at most the fixed mailbox bound before accepting completions;
            // newer Stop/replacement actions fence already queued source results.
            for _ in 0..ACTION_CAPACITY {
                let Some((action, command)) = self.shared.take_command() else {
                    break;
                };
                self.process_command(action, command);
                if self.shared.closing.load(Ordering::Acquire) {
                    break;
                }
            }
            if self.shared.closing.load(Ordering::Acquire) {
                break;
            }
            let revision = self.library.database_generation();
            if self.view.library_failure.is_none() && revision != self.view.database_generation {
                self.view.database_generation = revision;
                if self
                    .view
                    .sources
                    .confirmation
                    .as_ref()
                    .is_some_and(|c| c.catalog.is_none())
                {
                    self.view.sources.confirmation = None;
                }
                self.sources_dirty = true;
                self.queue_library_changed();
                self.refresh_page();
            }
            if let Some(reply) = self.library.poll_source_result() {
                self.source_result(reply);
            }
            for _ in 0..4 {
                if let Some(result) = self.library.try_result() {
                    self.result(result);
                } else {
                    break;
                }
            }
            let prepared = self
                .preparation
                .results
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take();
            if let Some(prepared) = prepared {
                self.prepared(prepared);
            }
            self.poll_retirement();
            self.retries();
            self.metadata_tick();
            #[cfg(test)]
            let eq_begin = std::time::Instant::now();
            self.eq_tick();
            let continuation_ready = self.collection_tick();
            #[cfg(test)]
            let eq_end = std::time::Instant::now();
            self.view.import = self.library.import_progress();
            if self.view.library_failure.is_some()
                && self.view.import.request_id != 0
                && !self.view.import.finished()
            {
                self.view.import.status = crate::import::ImportStatus::Failed;
                self.view.import.last_issue = crate::import::ImportIssue::Database;
            }
            if let Some(snapshot) = self.refresh_playback_snapshot() {
                let next = take_eof(
                    &mut self.eof_generation,
                    &snapshot,
                    self.view.library_failure.is_none()
                        && !self.view.sources.removing
                        && self.source.is_none()
                        && self.navigation.is_none()
                        && self.action == self.shared.latest_action.load(Ordering::Acquire),
                );
                self.observe_failure(&snapshot);
                self.view.playback = Some(snapshot);
                self.queue_restart_tick();
                if next {
                    // A continuous pair advances through consumed identity above.
                    // Terminal EOF has already proved that no successor exists.
                }
            }
            self.lyrics_tick();
            self.publish();
            if continuation_ready {
                #[cfg(feature = "row-input-diagnostics")]
                crate::collections::navigation_timing::record(
                    crate::collections::navigation_timing::Kind::Published,
                    0,
                    [
                        self.view.database_generation,
                        self.view.query_generation,
                        0,
                        0,
                    ],
                );
                self.notify_collection_continuation();
            }
            #[cfg(test)]
            let wait_begin = std::time::Instant::now();
            self.shared.wait_for_work(Duration::from_millis(20));
            #[cfg(test)]
            self.eq_timing_owner_turn([
                turn_begin,
                eq_begin,
                eq_end,
                wait_begin,
                std::time::Instant::now(),
            ]);
        }
        // Close abandons queued navigation and starts. An admitted Stop still
        // owns its zero position for the final checkpoint.
        if let Err(error) = self.library.retire_display_queries()
            && self.view.library_failure.is_none()
        {
            self.fail_shutdown("Library query retirement", &error.to_string());
        }
        if let Some(action) = self.shared.take_stop_for_close() {
            self.process_command(action, Command::Stop);
        }
        self.lyrics.cancel();
        self.view.lyrics.clear();
        self.collection_shutdown_drain();
        self.queue_shutdown_checkpoint();
        self.retire();
        self.view.state = ApplicationState::Closing;
        self.view.page = None;
        self.view.viewport_pages.clear();
        // Seal facade admission before closing its shared engine. Polling a
        // not-yet-closed facade can otherwise dispatch a pending replacement
        // into that already-closed engine and misreport Disconnected as panic.
        if let Some(playback) = &mut self.playback {
            playback.request_close();
        }
        if let Some(retiring) = &mut self.retiring {
            retiring.playback.request_close();
        }
        // The original field install can require a read-only outcome query.
        // Keep its SQL owner running until that admitted work settles.
        while self.fields_pending() {
            self.fields_tick();
            self.observe_closing_progress();
            self.publish();
            thread::sleep(Duration::from_millis(2));
        }
        self.library.request_shutdown();
        self.audio_engine.request_close();
        self.observe_closing_progress();
        self.publish();
        if let Some(playback) = self.playback.take() {
            self.retire_output(playback);
        }
        self.preparation.cancel();
        self.preparation.jobs.take();
        // Continue publishing Closing while every retained owner actually exits.
        // No new owner is admitted here and no driver deadline is inferred.
        while self.retiring.is_some()
            || self
                .preparation
                .owner
                .as_ref()
                .is_some_and(|owner| !owner.is_finished())
            || !self.library.shutdown_ready()
            || !self.audio_engine.finished()
            || !self.lyrics.shutdown_ready()
        {
            self.poll_retirement();
            if let Some(error) = self.library.try_terminal() {
                self.library_terminated(error);
                // Terminal library handling retires intent, but normal Close
                // remains the active application phase while other owners wait.
                self.view.state = ApplicationState::Closing;
            }
            if self
                .preparation
                .owner
                .as_ref()
                .is_some_and(JoinHandle::is_finished)
                && let Some(owner) = self.preparation.owner.take()
                && owner.join().is_err()
            {
                self.fail_shutdown("Source owner", "Worker panicked during close.");
            }
            self.observe_closing_progress();
            self.publish();
            let queue = self
                .shared
                .commands
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            drop(
                self.shared
                    .wake
                    .wait_timeout(queue, Duration::from_millis(20))
                    .unwrap_or_else(|e| e.into_inner()),
            );
        }
        if let Some(failure) = self.playback_join_failures.describe() {
            self.fail_shutdown("Playback owner", &failure);
        } else if let Some(failure) = self.view.playback.as_ref().and_then(|s| s.teardown_failure) {
            self.fail_shutdown(
                "Playback owner",
                &format!("Output teardown failed: {failure:?}"),
            );
        }
        if self.eq_lifecycle_failed() {
            self.fail_shutdown("EQ output lifecycle", "Original output cleanup was not positively confirmed; no lifecycle ACK or reusable ownership was fabricated.");
        }
        self.preparation.cancel();
        self.preparation.jobs.take();
        if let Some(owner) = self.preparation.owner.take()
            && owner.join().is_err()
        {
            self.fail_shutdown("Source owner", "Worker panicked during close.");
        }
        if !self.lyrics.join() {
            self.fail_shutdown("Lyric source owner", "Worker panicked during close.");
        }
        let result = self.library.finish_shutdown();
        if let Err(error) = result {
            self.fail_shutdown("Library owner", &error.to_string());
        }
        if !self.audio_engine.join() {
            self.fail_shutdown(
                "Provider owner",
                "Serial decoder/provider owner did not close safely.",
            );
        }
        self.close_eq_operations();
        self.close_metadata_saves();
        // Close seals public admission and skips further command execution.
        // Retain only the latest admitted gain preference from the bounded
        // mailbox; never execute queued playback/import work during shutdown.
        let closing_gain = self
            .shared
            .commands
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .rev()
            .find_map(|(_, command)| match command {
                Command::Gain(gain) => Some((*gain, self.view.gain_processed)),
                Command::AdmittedGain { gain, sequence } => Some((*gain, *sequence)),
                _ => None,
            });
        if let Some((gain, sequence)) = closing_gain {
            self.view.gain = gain;
            self.view.gain_processed = sequence;
        }
        if let Some(reason) = self.settings_write_block_reason() {
            self.fail_shutdown("Settings save", reason.message());
        } else {
            let settings = self.current_settings(self.view.metadata.saved.as_ref().clone());
            if let Err(error) =
                settings::save_settings_owned(&self.paths, &settings, &self.installation)
            {
                self.fail_shutdown("Settings save", &error.to_string());
            }
        }
        // A final SQL result may arrive after the last Closing poll. Original
        // joins above fence that result; project it without admitting more work.
        self.observe_closing_progress();
        self.view.state = ApplicationState::Closed;
        self.publish();
    }
    fn observe_failure(&mut self, snapshot: &DeviceSnapshot) {
        if let Some(failure) = snapshot.teardown_failure
            && self.teardown_seen != Some(failure)
        {
            self.teardown_seen = Some(failure);
            self.fail(&format!("Output teardown failed for stream {}. Close and restart before playing again: {failure:?}", failure.stream_generation));
        }
        let actual_terminal = self
            .playback
            .as_ref()
            .or_else(|| self.retiring.as_ref().map(|r| &r.playback))
            .and_then(|p| p.terminal_failure());
        let terminal = actual_terminal
            .clone()
            .or_else(|| self.queue_retained_tuple_event());
        let (interruption, deferred_tuple_change) =
            terminal.as_ref().map_or((None, false), |event| {
                self.queue_tuple_change_projection(event, snapshot)
            });
        if deferred_tuple_change {
            return;
        }
        let classified_original = terminal.as_ref().is_some_and(|event| {
            self.view
                .playback_interruption
                .is_some_and(|n| n.generation() == event.generation)
                && eq::completed_tuple_change_notice(event, None).is_some()
        });
        if classified_original
            && terminal.as_ref().is_some_and(|event| {
                snapshot.failure.is_none()
                    || event.completed_tuple_change.is_some_and(|p| {
                        snapshot.source_session == p.boundary.identity.source_generation
                    })
            })
        {
            // Canonical history is irreversible. EOF, later control generations
            // or a different action cannot turn this same confirmed occurrence
            // back into an error. Existing independent errors remain untouched.
            return;
        }
        // A copied predecessor event can classify its own confirmed notice;
        // it cannot replace an unrelated new owner's actual failure.
        let terminal =
            if !classified_original && (actual_terminal.is_some() || interruption.is_some()) {
                terminal
            } else {
                None
            };
        if let Some((generation, failure, detail)) = terminal
            .map(|event| (event.generation, event.failure, event.detail))
            .or_else(|| {
                snapshot
                    .failure
                    .map(|failure| (snapshot.generation, failure, None))
            })
        {
            let unchanged = self
                .failure_seen
                .as_ref()
                .is_some_and(|(seen, cause, prior)| {
                    *seen == generation
                        && *cause == failure
                        && match (prior, &detail) {
                            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                            (None, None) => true,
                            _ => false,
                        }
                });
            let unchanged = unchanged && self.view.playback_interruption == interruption;
            if !unchanged {
                self.failure_seen = Some((generation, failure, detail.clone()));
                self.view.playback_interruption = interruption;
                let origin = snapshot
                    .teardown_failure
                    .map(|t| t.stream_generation)
                    .unwrap_or(generation);
                if interruption.is_some() {
                    // Exact proof+Queue+fresh content classify the occurrence;
                    // Arc identity only identifies our old display projection.
                    let ours =
                        self.terminal_error_projection
                            .as_ref()
                            .is_some_and(|(seen, weak)| {
                                *seen == generation
                                    && weak.upgrade().is_some_and(|prior| {
                                        self.view
                                            .error
                                            .as_ref()
                                            .is_some_and(|current| Arc::ptr_eq(current, &prior))
                                    })
                            });
                    if ours {
                        self.view.error = None;
                    }
                    self.terminal_error_projection = None;
                } else if let DeviceFailure::InitialDspRejected(reason) = failure
                    && snapshot.teardown_failure.is_none()
                {
                    let cause = match reason {
                        crate::eq_contract::DspReason::PrimingUnqualified => {
                            "Saved EQ/ReplayGain processing is outside the qualified startup scope for this source/output."
                        }
                        crate::eq_contract::DspReason::Stale => {
                            "The captured processing request no longer matches the current source/output."
                        }
                        _ => "The processing startup request was rejected.",
                    };
                    // Keep the full original Retirement in TerminalFailure.detail;
                    // routine UI feedback is a bounded typed explanation.
                    let recovery = if snapshot.generation == generation
                        && self.eq_retry_is_explicit_start(snapshot)
                    {
                        "Review processing settings, then press Play to recheck current Saved settings."
                    } else {
                        "An explicit new playback start must recheck Saved; interrupted-session recovery retains admitted settings."
                    };
                    self.fail(&format!("Playback start refused (generation {origin}, {reason:?}). {cause} Settings remain saved. {recovery}"));
                } else if let Some(detail) = detail {
                    let recovery = if snapshot.teardown_failure.is_some() {
                        "Close and restart before playing again. "
                    } else {
                        ""
                    };
                    self.fail(&format!(
                        "{recovery}Playback failure (generation {origin}): {detail}"
                    ));
                } else {
                    self.fail(&format!(
                        "Playback stopped: {failure:?} (generation {origin})"
                    ));
                }
                if interruption.is_none() && self.view.library_failure.is_none() {
                    self.terminal_error_projection = self
                        .view
                        .error
                        .as_ref()
                        .map(|value| (generation, Arc::downgrade(value)));
                }
            }
        }
    }
    /// Recheck immediately before starting after setup/old-owner join, while
    /// frontend command admission is fenced by its short mailbox lock.
    #[cfg(test)]
    fn preparation_fence(&mut self, epoch: u64, revision: u64) -> bool {
        if self.library_playback_unavailable() || self.shared.closing.load(Ordering::Acquire) {
            return false;
        }
        if !self
            .source
            .as_ref()
            .is_some_and(|s| s.epoch == epoch && epoch == self.epoch)
        {
            return false;
        }
        if self.action != self.shared.latest_action.load(Ordering::Acquire)
            || revision != self.library.database_generation()
        {
            self.source_retry = true;
            self.preparation.cancel();
            return false;
        }
        true
    }
    fn library_playback_unavailable(&mut self) -> bool {
        if let Some(error) = self.library.try_terminal() {
            self.library_terminated(error);
        }
        if self.library.status() == WorkerStatus::Running && self.view.library_failure.is_none() {
            return false;
        }
        // A requested shutdown also retires preparation, without inventing a
        // fatal error. Existing output and pins remain owned until normal close.
        self.retire();
        true
    }
}

fn bounded_transport_text(text: &str, scalars: usize) -> Arc<str> {
    let end = text
        .char_indices()
        .nth(scalars)
        .map_or(text.len(), |(end, _)| end);
    text[..end].into()
}
fn take_eof(seen: &mut Option<u64>, snapshot: &DeviceSnapshot, idle: bool) -> bool {
    if idle && snapshot.state == DeviceState::Ended && *seen != Some(snapshot.generation) {
        *seen = Some(snapshot.generation);
        true
    } else {
        false
    }
}
fn seek_source_frame(seconds: f64, source_rate: u32, total: Option<u64>) -> Option<u64> {
    if source_rate == 0 || !seconds.is_finite() || seconds < 0.0 {
        return None;
    }
    let frames = seconds * f64::from(source_rate);
    // u64::MAX rounds to 2^64 in f64; reject that boundary before casting.
    if !frames.is_finite() || frames >= u64::MAX as f64 {
        return None;
    }
    let frames = frames as u64;
    Some(total.map_or(frames, |total| frames.min(total)))
}

fn seek_is_current(
    snapshot: &DeviceSnapshot,
    selected: Option<TrackId>,
    track: TrackId,
    generation: u64,
    source_session: u64,
    idle: bool,
) -> bool {
    idle && selected == Some(track)
        && snapshot.generation == generation
        && snapshot.source_session == source_session
        && snapshot.seek_available
        && snapshot.failure.is_none()
        && snapshot.teardown_failure.is_none()
        && matches!(
            snapshot.state,
            DeviceState::Playing
                | DeviceState::Paused
                | DeviceState::Draining
                | DeviceState::Opening
                | DeviceState::StoppingIO
        )
}

#[cfg(all(test, feature = "original-startup-eq-diagnostics"))]
#[path = "../dev/diagnostics/eq_closed_composition.rs"]
pub(crate) mod closed_eq_composition;
#[cfg(test)]
mod correction_tests;
#[cfg(test)]
mod navigation_revision_tests;
#[cfg(test)]
mod settled_count_tests;
#[cfg(test)]
#[path = "../dev/tests/support/eq_startup_scenario_20261023.rs"]
mod startup_probe;
#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "../dev/tests/application_eq_wake.rs"]
mod eq_wake_tests;

#[cfg(test)]
pub(crate) use eq::NativeApplicationCase;
