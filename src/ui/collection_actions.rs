//! Finite preparation driver. SQL owns union/order; Application owns publication.
use super::lifecycle::{TerminalDisposition, TerminalRecovery, TerminalWake};
use kouphonic::{
    application::{
        Application, FieldActionProof, PreparationIntent, QueueCommand, QueueOutcome, QueueTicket,
    },
    collections::{
        CollectionCleanup, CollectionId, CollectionStamp, SnapshotOutcome, playlists::PlaylistOrder,
    },
    query::TrackId,
    worker::collections::{self as w, actions as a, groups as g, playlists as p, selection as s},
};

#[derive(Clone, Copy)]
pub enum Input {
    CapturedGroups {
        capture: g::CaptureToken,
        order: a::TrackOrder,
    },
    OrderedMenuTrack {
        capture: s::CaptureToken,
        serial: u64,
        order: a::TrackOrder,
    },
    MenuTrack {
        capture: s::CaptureToken,
        serial: u64,
    },
    Track {
        scope: s::ScopeToken,
        track: TrackId,
    },
    CapturedPlaylists {
        capture: p::CaptureToken,
        order: PlaylistOrder,
    },
    Playlists {
        scope: p::ScopeToken,
        kind: p::CaptureKind,
        order: PlaylistOrder,
    },
}
#[derive(Clone, Copy)]
enum Capture {
    Groups(g::CaptureToken),
    Track(s::CaptureToken),
    Playlists(p::CaptureToken),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Grant,
    Capture,
    Build,
    ReclaimGenerations,
    Admit,
    Continue,
    Prepared,
    Outcome,
    Retire,
    CaptureRetire,
    Handoff,
    AwaitAck,
    Done,
    Halted,
}
/// Notification routing only. None of these observations grants a command or
/// consumes a reply; Runnable permits one bounded existing next() attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServiceReadiness {
    AwaitReply,
    AwaitGrant,
    AwaitAcknowledgment,
    Blocked,
    Finished,
    Runnable,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EffectTarget {
    Existing(CollectionStamp),
    Temporary,
    NewQueue,
    NewPlaylist,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PublicationEffect {
    Pending,
    /// Exact indexed receipt; this identity survives failed/superseded UI ack.
    Published(CollectionId),
    /// Original Application acknowledgment, without a returned destination ID.
    Completed,
    NotPublished,
    /// A failure/supersession is not proof that publication did not commit.
    ReadbackRequired,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActionEffect {
    pub target: EffectTarget,
    pub publication: PublicationEffect,
}
impl ActionEffect {
    pub fn changed_collection(self) -> Option<CollectionId> {
        match (self.target, self.publication) {
            (_, PublicationEffect::Published(id)) => Some(id),
            (EffectTarget::Existing(stamp), PublicationEffect::Completed) => Some(stamp.id),
            _ => None,
        }
    }
}
pub struct Driver {
    intent: Option<PreparationIntent>,
    ticket: QueueTicket,
    input: Input,
    destination: a::Destination,
    track_capture_document: Option<FieldActionProof>,
    capture: Option<Capture>,
    owns_capture: bool,
    action: Option<a::ActionToken>,
    prepared: Option<a::PreparedAction>,
    phase: Phase,
    pending: Option<(u64, Phase)>,
    serial: u64,
    cancelled: bool,
    pub transferred_menu: Option<u64>,
    pub groups_transferred: bool,
    pub error: Option<String>,
    returned: Option<Box<QueueCommand>>,
    observed: Option<SnapshotOutcome>,
    unresolved_receipt: bool,
    retirement_failed: bool,
    pub result: Option<QueueOutcome>,
    recovery: TerminalRecovery,
    #[cfg(test)]
    handoff_refusal: Option<kouphonic::application::CommandAdmission>,
}
impl Driver {
    pub fn new(intent: PreparationIntent, input: Input, destination: a::Destination) -> Self {
        let ticket = intent.ticket();
        let capture = match input {
            Input::CapturedGroups { capture, .. } => Some(Capture::Groups(capture)),
            Input::MenuTrack { capture, .. } | Input::OrderedMenuTrack { capture, .. } => {
                Some(Capture::Track(capture))
            }
            Input::CapturedPlaylists { capture, .. } => Some(Capture::Playlists(capture)),
            _ => None,
        };
        let owns_capture = matches!(
            input,
            Input::CapturedPlaylists { .. } | Input::CapturedGroups { .. }
        );
        Self {
            intent: Some(intent),
            ticket,
            input,
            destination,
            track_capture_document: None,
            capture,
            owns_capture,
            action: None,
            prepared: None,
            phase: Phase::Grant,
            pending: None,
            serial: 0,
            cancelled: false,
            transferred_menu: None,
            groups_transferred: false,
            error: None,
            returned: None,
            observed: None,
            unresolved_receipt: false,
            retirement_failed: false,
            result: None,
            recovery: TerminalRecovery::default(),
            #[cfg(test)]
            handoff_refusal: None,
        }
    }
    pub fn ticket(&self) -> QueueTicket {
        self.ticket
    }
    #[cfg(test)]
    pub fn diagnostic_state(&self) -> String {
        format!("ticket={:?} phase={:?} pending={:?} intent={} capture={} owns_capture={} action={} prepared={} returned={} cancelled={} unresolved_receipt={} retirement_failed={} result={:?} observed={:?} error={:?}",
            self.ticket,self.phase,self.pending,self.intent.is_some(),self.capture.is_some(),
            self.owns_capture,self.action.is_some(),self.prepared.is_some(),self.returned.is_some(),
            self.cancelled,self.unresolved_receipt,self.retirement_failed,self.result,self.observed,self.error)
    }
    #[cfg(feature = "row-input-diagnostics")]
    pub fn diagnostic_waiting_ack(&self) -> bool {
        self.phase == Phase::AwaitAck
    }
    pub fn is_groups(&self) -> bool {
        matches!(self.input, Input::CapturedGroups { .. })
    }
    pub fn is_keyboard_row_play(&self) -> bool {
        matches!(self.input, Input::Track { .. })
            && matches!(self.destination, a::Destination::Temporary)
    }
    pub fn with_track_capture_document(mut self, document: Option<FieldActionProof>) -> Self {
        self.track_capture_document = document;
        self
    }
    pub fn track_capture_document(&self) -> Option<FieldActionProof> {
        if self.phase == Phase::Capture {
            self.track_capture_document
        } else {
            None
        }
    }
    pub fn done(&self) -> bool {
        self.phase == Phase::Done
    }
    pub fn blocked(&self) -> bool {
        self.phase == Phase::Halted
    }
    pub fn observed_outcome(&self) -> Option<SnapshotOutcome> {
        self.observed
    }
    /// Read before discarding this driver. Composition may narrow invalidation
    /// with the target/confirmed ID, but never use it as fresh action authority.
    pub fn action_effect(&self) -> ActionEffect {
        let target = match &self.destination {
            a::Destination::Append(stamp) => EffectTarget::Existing(*stamp),
            a::Destination::Temporary => EffectTarget::Temporary,
            a::Destination::CreateQueue(_) => EffectTarget::NewQueue,
            a::Destination::CreatePlaylist(_) => EffectTarget::NewPlaylist,
        };
        let publication = match self.observed {
            Some(SnapshotOutcome::Published(id) | SnapshotOutcome::Retired(Some(id))) => {
                PublicationEffect::Published(id)
            }
            Some(SnapshotOutcome::Retired(None)) => PublicationEffect::NotPublished,
            _ if self.result == Some(QueueOutcome::Completed) => PublicationEffect::Completed,
            _ if self.result.is_some() || self.error.is_some() => {
                PublicationEffect::ReadbackRequired
            }
            _ => PublicationEffect::Pending,
        };
        ActionEffect {
            target,
            publication,
        }
    }
    pub fn service_readiness(&self, app: &Application) -> ServiceReadiness {
        if self.pending.is_some() {
            return ServiceReadiness::AwaitReply;
        }
        match self.phase {
            Phase::Done => return ServiceReadiness::Finished,
            Phase::AwaitAck => return ServiceReadiness::AwaitAcknowledgment,
            Phase::Halted => return ServiceReadiness::Blocked,
            _ => (),
        }
        if self.recovery.sql_unavailable() {
            // Mirror next's sole SQL-free terminal handoff. Never spin on an
            // unavailable owner that still retains a SQL token or capture.
            let affine = self.cancelled
                && ((self.intent.is_some() && self.returned.is_none())
                    || (self.intent.is_none()
                        && matches!(
                            self.returned.as_deref(),
                            Some(QueueCommand::PreparationRetired(_))
                        )))
                && self.action.is_none()
                && !self.owns_capture;
            return if affine {
                ServiceReadiness::Runnable
            } else {
                ServiceReadiness::Blocked
            };
        }
        if self.phase == Phase::Grant
            && !self.cancelled
            && self
                .held_intent()
                .is_some_and(|intent| app.queue_preparation_current(intent))
            && !app.queue_preparation_ready(self.ticket)
        {
            ServiceReadiness::AwaitGrant
        } else {
            ServiceReadiness::Runnable
        }
    }
    fn halt(&mut self, error: &str) -> String {
        let mut end = error.len().min(2048);
        while !error.is_char_boundary(end) {
            end -= 1;
        }
        let error = error[..end].to_owned();
        self.error = Some(error.clone());
        self.phase = Phase::Halted;
        self.recovery.failed();
        error
    }
    /// A confirmed facade refusal leaves this driver owning the exact command.
    /// Recover its affine intent before cancellation; do not retry publication.
    fn recover_returned(&mut self) {
        let Some(command) = self.returned.take() else {
            return;
        };
        match *command {
            QueueCommand::PreparedAction { intent, prepared } => {
                self.intent = Some(intent);
                self.action = Some(prepared.token);
                self.prepared = Some(prepared);
            }
            QueueCommand::PreparationRetired(intent) => self.intent = Some(intent),
            other => {
                self.returned = Some(Box::new(other));
                self.halt("Unexpected returned preparation command; ownership was retained.");
            }
        }
    }
    pub fn cancel(&mut self) {
        if matches!(self.phase, Phase::AwaitAck | Phase::Done) {
            return;
        }
        self.cancelled = true;
        self.recover_returned();
    }
    fn held_intent(&self) -> Option<&PreparationIntent> {
        self.intent
            .as_ref()
            .or_else(|| match self.returned.as_deref()? {
                QueueCommand::PreparedAction { intent, .. }
                | QueueCommand::PreparationRetired(intent) => Some(intent),
                _ => None,
            })
    }
    pub fn next(&mut self, app: &Application) -> Option<(u64, w::Request)> {
        // A matching retirement reply may arrive after fatal SQL publication.
        // A preparation with no acquired SQL owner can also retire its grant.
        // These affine acknowledgments need no SQL. A fatal snapshot never
        // substitutes for an actual retirement reply while a token is retained.
        if self.recovery.sql_unavailable()
            && self.pending.is_none()
            && self.cancelled
            && ((self.intent.is_some() && self.returned.is_none())
                || (self.intent.is_none()
                    && matches!(
                        self.returned.as_deref(),
                        Some(QueueCommand::PreparationRetired(_))
                    )))
            && self.action.is_none()
            && !self.owns_capture
        {
            self.prepared = None;
            self.phase = Phase::Handoff;
            self.handoff(app);
            return None;
        }
        if self.recovery.sql_unavailable()
            || self.pending.is_some()
            || matches!(self.phase, Phase::Done | Phase::AwaitAck | Phase::Halted)
        {
            return None;
        }
        if self
            .held_intent()
            .is_some_and(|intent| !app.queue_preparation_current(intent))
        {
            self.cancel();
        }
        if self.phase == Phase::Halted {
            return None;
        }
        if self.cancelled
            && !matches!(
                self.phase,
                Phase::Outcome | Phase::Retire | Phase::CaptureRetire
            )
        {
            self.prepared = None;
            self.phase = if self.action.is_some() {
                Phase::Retire
            } else if self.owns_capture {
                Phase::CaptureRetire
            } else {
                Phase::Handoff
            };
        }
        if self.phase == Phase::Grant {
            if !app.queue_preparation_ready(self.ticket) {
                return None;
            }
            self.phase = if self.capture.is_some() {
                Phase::ReclaimGenerations
            } else {
                Phase::Capture
            };
        }
        let request = match self.phase {
            Phase::Capture => match self.input {
                Input::Track { scope, track, .. } => w::Request::Selection(s::Request::OpenCapture {
                    token: scope,
                    kind: s::CaptureKind::SingleRow(track),
                }),
                Input::Playlists { scope, kind, .. } => {
                    w::Request::PlaylistsSelection(p::Request::OpenCapture { token: scope, kind })
                }
                _ => return None,
            },
            Phase::Build => {
                w::Request::PlaylistsSelection(p::Request::BuildCapture(match self.capture? {
                    Capture::Playlists(token) => token,
                    _ => return None,
                }))
            }
            Phase::ReclaimGenerations => w::Request::Reclaim,
            Phase::Admit => w::Request::Action(match self.capture? {
                Capture::Groups(capture) => a::Request::AdmitGroups {
                    capture,
                    destination: self.destination.clone(),
                    order: match self.input {
                        Input::CapturedGroups { order, .. } => order,
                        _ => return None,
                    },
                },
                Capture::Track(capture) => a::Request::AdmitOrdered {
                    capture,
                    destination: self.destination.clone(),
                    order: match self.input {
                        Input::OrderedMenuTrack { order, .. } => order,
                        _ => a::TrackOrder::Stored,
                    },
                },
                Capture::Playlists(capture) => a::Request::AdmitPlaylists {
                    capture,
                    destination: self.destination.clone(),
                    order: match self.input {
                        Input::Playlists { order, .. } | Input::CapturedPlaylists { order, .. } => {
                            order
                        }
                        _ => return None,
                    },
                },
            }),
            Phase::Continue => w::Request::Action(a::Request::Continue(self.action?)),
            // Progress(Prepared) is not the sealed scalar receipt. Ask explicitly.
            Phase::Prepared => w::Request::Action(a::Request::Prepared(self.action?)),
            Phase::Outcome => w::Request::Action(a::Request::Outcome(self.action?)),
            Phase::Retire => w::Request::Action(a::Request::Retire(self.action?)),
            Phase::CaptureRetire => match self.capture? {
                Capture::Groups(token) => {
                    w::Request::GroupsSelection(g::Request::RetireCapture(token))
                }
                Capture::Track(token) => w::Request::Selection(s::Request::RetireCapture(token)),
                Capture::Playlists(token) => {
                    w::Request::PlaylistsSelection(p::Request::RetireCapture(token))
                }
            },
            Phase::Handoff => {
                self.handoff(app);
                return None;
            }
            _ => return None,
        };
        self.serial = self
            .serial
            .checked_add(1)
            .expect("action request identity exhausted");
        self.pending = Some((self.serial, self.phase));
        Some((self.serial, request))
    }
    /// Only a confirmed nonexecution may clear a pending request for reissue.
    pub fn not_admitted(&mut self, local: u64) {
        if self.pending.is_some_and(|p| p.0 == local) {
            self.pending = None;
        }
    }
    fn take(&mut self, local: u64) -> Result<Phase, String> {
        let (expected, phase) = self.pending.ok_or("No matching action request")?;
        if expected != local {
            return Err("Mismatched action request".into());
        }
        self.pending = None;
        Ok(phase)
    }
    pub fn admission_pending(&self, local: u64) -> bool {
        self.pending == Some((local, Phase::Admit))
    }
    pub fn generations_reclaimed(
        &mut self,
        local: u64,
        progress: CollectionCleanup,
    ) -> Result<(), String> {
        if self.take(local)? != Phase::ReclaimGenerations {
            return Err(self.halt("Unexpected collection reclaim reply; ownership was retained."));
        }
        // Reclaim only unpinned retired generations, one SQL chunk per reply.
        // Stop when no reclaimable generation remains.
        if progress.removed_members == 0 && !progress.removed_generation {
            self.phase = Phase::Admit;
        }
        Ok(())
    }
    pub fn selection(&mut self, local: u64, response: &s::Response) -> Result<(), String> {
        let phase = self.take(local)?;
        match (phase, response) {
            (Phase::Capture, s::Response::Capture(token)) => {
                self.capture = Some(Capture::Track(*token));
                self.owns_capture = true;
                self.phase = Phase::ReclaimGenerations;
            }
            (Phase::CaptureRetire, s::Response::Done) => {
                self.capture = None;
                self.owns_capture = false;
                self.phase = Phase::Handoff;
            }
            _ => {
                return Err(
                    self.halt("Unexpected action capture response; known ownership was retained.")
                );
            }
        }
        Ok(())
    }
    pub fn playlists(&mut self, local: u64, response: &p::Response) -> Result<(), String> {
        let phase = self.take(local)?;
        match (phase, response) {
            (Phase::Capture, p::Response::Capture(token)) => {
                self.capture = Some(Capture::Playlists(*token));
                self.owns_capture = true;
                self.phase = if matches!(
                    self.input,
                    Input::Playlists {
                        kind: p::CaptureKind::Checked,
                        ..
                    }
                ) {
                    Phase::Build
                } else {
                    Phase::ReclaimGenerations
                };
            }
            (Phase::Build, p::Response::Progress { complete, .. }) => {
                self.phase = if *complete {
                    Phase::ReclaimGenerations
                } else {
                    Phase::Build
                }
            }
            (Phase::CaptureRetire, p::Response::Done) => {
                self.capture = None;
                self.owns_capture = false;
                self.phase = Phase::Handoff;
            }
            _ => {
                return Err(self
                    .halt("Unexpected playlist capture response; known ownership was retained."));
            }
        }
        Ok(())
    }
    pub fn action(&mut self, local: u64, response: &a::Response) -> Result<(), String> {
        let phase = self.take(local)?;
        match (phase, response) {
            (Phase::Admit, a::Response::Admitted(token)) => {
                self.groups_transferred = matches!(self.input, Input::CapturedGroups { .. });
                self.action = Some(*token);
                self.owns_capture = false;
                if let Input::MenuTrack { serial, .. } | Input::OrderedMenuTrack { serial, .. } =
                    self.input
                {
                    self.transferred_menu = Some(serial);
                }
                self.capture = None;
                self.phase = Phase::Continue;
            }
            (Phase::Continue, a::Response::Progress { phase, .. }) => {
                self.phase = if *phase == a::Phase::Prepared {
                    Phase::Prepared
                } else {
                    Phase::Continue
                }
            }
            (Phase::Prepared, a::Response::Prepared(prepared)) => {
                if self.action != Some(prepared.token)
                    || prepared.first.is_none() != (prepared.count == 0)
                {
                    return Err(
                        self.halt("Prepared action receipt did not match its admitted owner.")
                    );
                }
                self.prepared = Some(*prepared);
                self.phase = Phase::Handoff;
            }
            (Phase::Outcome, a::Response::Outcome(SnapshotOutcome::NotRetained))
            | (Phase::Retire, a::Response::Outcome(SnapshotOutcome::NotRetained)) => {
                self.observed = Some(SnapshotOutcome::NotRetained);
                self.unresolved_receipt = true;
                return Err(self.halt("Action outcome is no longer retained; no publication, replay or successful retirement was inferred."));
            }
            (Phase::Outcome, a::Response::Outcome(outcome)) => {
                self.observed = Some(*outcome);
                self.phase = Phase::Retire;
            }
            (
                Phase::Retire,
                a::Response::Outcome(
                    outcome @ (SnapshotOutcome::Retired(_) | SnapshotOutcome::Published(_)),
                ),
            ) => {
                // The matching Retire reply proves actual action-owner release.
                // A published head remains published; cancellation never undoes it.
                self.observed = Some(*outcome);
                self.action = None;
                self.prepared = None;
                self.phase = Phase::Handoff;
            }
            _ => {
                return Err(
                    self.halt("Unexpected prepared action response; ownership was retained.")
                );
            }
        }
        Ok(())
    }
    pub fn groups(&mut self, local: u64, response: &g::Response) -> Result<(), String> {
        let phase = self.take(local)?;
        if phase == Phase::CaptureRetire && matches!(response, g::Response::Done) {
            self.capture = None;
            self.owns_capture = false;
            self.phase = Phase::Handoff;
            Ok(())
        } else {
            Err(self.halt("Unexpected group capture retirement reply; ownership was retained."))
        }
    }
    pub fn failed(&mut self, local: u64, error: String) {
        let Ok(phase) = self.take(local) else {
            return;
        };
        self.error = Some(error);
        self.cancelled = true;
        if matches!(phase, Phase::Outcome | Phase::CaptureRetire) {
            let reason = format!(
                "Action terminal readback or retirement failed; ownership was retained for an explicit terminal retry. {}",
                self.error.as_deref().unwrap_or_default()
            );
            self.halt(&reason);
        } else if self.action.is_some() {
            if phase == Phase::Retire {
                if self.retirement_failed {
                    let reason = format!(
                        "Action retirement failed again after readback; ownership was retained. {}",
                        self.error.as_deref().unwrap_or_default()
                    );
                    self.halt(&reason);
                } else {
                    self.retirement_failed = true;
                    self.phase = Phase::Outcome;
                }
            } else {
                self.phase = Phase::Retire;
            }
        } else if self.owns_capture {
            self.phase = Phase::CaptureRetire;
        } else {
            self.phase = Phase::Handoff;
        }
    }
    /// Explicit readback/cleanup retry only. This never resumes Continue/Publish.
    pub fn retry_terminal(&mut self) -> Result<(), String> {
        if self.recovery.sql_unavailable() {
            return Err("The original SQL owner is unavailable; ownership was preserved.".into());
        }
        if self.phase != Phase::Halted || self.pending.is_some() {
            return Err("No halted action terminal work.".into());
        }
        if self.unresolved_receipt {
            return Err(
                "The original action receipt is not retained; no replay is permitted.".into(),
            );
        }
        self.cancelled = true;
        self.phase = if self.action.is_some() {
            self.retirement_failed = true;
            Phase::Outcome
        } else if self.owns_capture {
            Phase::CaptureRetire
        } else {
            Phase::Handoff
        };
        Ok(())
    }
    /// Root calls this on close, distinct owner progress, or explicit Retry.
    /// Accepted replies/acks must still be delivered after SqlUnavailable.
    pub fn terminal_wakeup(&mut self, wake: TerminalWake) -> TerminalDisposition {
        if matches!(wake, TerminalWake::Closing | TerminalWake::SqlUnavailable) {
            self.cancel();
        }
        if self.recovery.admit(wake, self.blocked()) && self.retry_terminal().is_err() {
            self.recovery.preserve();
        }
        self.recovery.disposition()
    }
    pub fn terminal_disposition(&self) -> TerminalDisposition {
        self.recovery.disposition()
    }
    fn handoff(&mut self, app: &Application) {
        let command = if let Some(command) = self.returned.take() {
            *command
        } else if let Some(prepared) = self.prepared.take().filter(|_| !self.cancelled) {
            QueueCommand::PreparedAction {
                intent: self.intent.take().expect("original preparation intent"),
                prepared,
            }
        } else {
            QueueCommand::PreparationRetired(
                self.intent.take().expect("original preparation intent"),
            )
        };
        // These commands use the same Application prepared-command facade as
        // complete/finish_retired. Confirmed refusal returns the affine command.
        #[cfg(test)]
        let result = if let Some(reason) = self.handoff_refusal.take() {
            Err((reason, Box::new(command)))
        } else {
            app.retry_queue_preparation(command)
        };
        #[cfg(not(test))]
        let result = app.retry_queue_preparation(command);
        match result {
            Ok(_) => {
                self.phase = Phase::AwaitAck;
                self.action = None;
            }
            Err((_, command)) => {
                self.returned = Some(command);
                self.phase = Phase::Handoff;
            }
        }
    }
    pub fn acknowledge(&mut self, ack: kouphonic::application::QueueAcknowledgment) {
        if self.phase == Phase::AwaitAck && ack.ticket == self.ticket {
            self.result = Some(ack.outcome);
            self.phase = Phase::Done;
        }
    }
}

#[cfg(test)]
library_fixture_tests! {
    #[path = "../../dev/tests/collection_action_driver.rs"]
    mod tests;
}
