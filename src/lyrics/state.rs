//! Pure frontend state. The adapter must supply already admitted transport/ACK identities.
use super::parser::Document;
use crate::lyrics_contract::{CueAction, DocumentIdentity};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Transport {
    pub document: DocumentIdentity,
    pub generation: u64,
    pub output_epoch: u64,
    pub request_id: u64,
}
impl Transport {
    fn valid(self) -> bool {
        self.document.valid() && self.generation != 0 && self.request_id != 0
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AckKind {
    Pause,
    PausedSeek,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Running,
    PendingSeek,
    Paused(AckKind),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PositionBasis {
    Consumed,
    AcknowledgedPause,
    AcknowledgedPausedSeek,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clock {
    pub transport: Transport,
    pub source_sample_rate: u32,
    pub played_position_frames: u64,
    pub clock_available: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PositionAck {
    pub transport: Transport,
    pub kind: AckKind,
    pub frames: u64,
    pub source_sample_rate: u32,
}
#[derive(Debug)]
pub struct FollowState {
    pub document: DocumentIdentity,
    transport: Option<Transport>,
    mode: Mode,
    pub active_group: Option<usize>,
    pub basis: Option<PositionBasis>,
    deadline_ms: Option<u64>,
    last_manual_ms: Option<u64>,
    needs_center: bool,
    position_ms: Option<u64>,
    consumed_transport: Option<Transport>,
}
impl FollowState {
    pub fn new(document: DocumentIdentity) -> Self {
        Self {
            document,
            transport: None,
            mode: Mode::Running,
            active_group: None,
            basis: None,
            deadline_ms: None,
            last_manual_ms: None,
            needs_center: false,
            position_ms: None,
            consumed_transport: None,
        }
    }
    /// Retains text and prior highlight across control epochs. Source replacement creates a new state.
    pub fn admit_transport(&mut self, transport: Transport, mode: Mode) -> bool {
        if transport.document != self.document || !transport.valid() {
            return false;
        }
        // Callers admit only current transport; a previously issued epoch cannot roll state back.
        if let Some(old) = self.transport {
            if transport.generation < old.generation {
                return false;
            }
            if transport.generation == old.generation {
                if transport.request_id != old.request_id {
                    return false;
                }
                // A pending command can acquire/retire its actual output owner without
                // creating another control generation. Only the current adapter admits that edge.
                if transport.output_epoch != old.output_epoch
                    && self.mode != Mode::PendingSeek
                    && !(old.output_epoch == 0 && transport.output_epoch != 0)
                {
                    return false;
                }
            }
        }
        self.transport = Some(transport);
        self.mode = mode;
        true
    }
    pub fn seeking(&self) -> bool {
        self.mode == Mode::PendingSeek
    }
    pub(super) fn presentation_transport(&self) -> (Option<Transport>, Mode) {
        (self.transport, self.mode)
    }
    fn milliseconds(frames: u64, rate: u32) -> Option<u64> {
        if rate == 0 {
            return None;
        }
        (u128::from(frames) * 1000 / u128::from(rate))
            .try_into()
            .ok()
    }
    fn set_position(&mut self, doc: &Document, ms: u64, basis: PositionBasis) {
        // Most playback updates remain inside the current cue interval. Check
        // its actual bounds before searching, including after a backward ACK.
        let in_current_group = self.active_group.is_some_and(|index| {
            doc.groups.get(index).is_some_and(|group| {
                group.effective_ms <= ms
                    && doc
                        .groups
                        .get(index + 1)
                        .is_none_or(|next| ms < next.effective_ms)
            })
        });
        let group = if in_current_group {
            self.active_group
        } else {
            doc.active_group(ms)
        };
        if self.active_group != group {
            self.needs_center = true;
        }
        self.active_group = group;
        self.position_ms = Some(ms);
        self.basis = Some(basis);
    }
    pub fn observe_clock(&mut self, doc: &Document, clock: Clock) -> bool {
        if self.mode != Mode::Running
            || !clock.clock_available
            || clock.transport.output_epoch == 0
            || self.transport != Some(clock.transport)
        {
            return false;
        }
        // Monotonicity within one consumed epoch; seeks change admitted transport.
        let Some(ms) = Self::milliseconds(clock.played_position_frames, clock.source_sample_rate)
        else {
            return false;
        };
        if self.consumed_transport == Some(clock.transport)
            && self.position_ms.is_some_and(|p| ms < p)
        {
            return false;
        }
        self.set_position(doc, ms, PositionBasis::Consumed);
        self.consumed_transport = Some(clock.transport);
        true
    }
    pub fn observe_ack(&mut self, doc: &Document, ack: PositionAck) -> bool {
        if self.transport != Some(ack.transport) || self.mode != Mode::Paused(ack.kind) {
            return false;
        }
        let basis = match ack.kind {
            AckKind::Pause => PositionBasis::AcknowledgedPause,
            AckKind::PausedSeek => PositionBasis::AcknowledgedPausedSeek,
        };
        let Some(ms) = Self::milliseconds(ack.frames, ack.source_sample_rate) else {
            return false;
        };
        self.set_position(doc, ms, basis);
        true
    }
    pub fn action(&self, doc: &Document, cue_id: u32) -> Option<CueAction> {
        self.cue_action(doc, doc.cue(cue_id)?)
    }
    /// Display lines already carry a sorted cue index. Do not rescan every cue
    /// for each row of every animation/geometry publication.
    pub(super) fn action_at(&self, doc: &Document, index: usize) -> Option<CueAction> {
        self.cue_action(doc, doc.cues.get(index)?)
    }
    fn cue_action(&self, doc: &Document, cue: &super::parser::Cue) -> Option<CueAction> {
        if !doc.synchronized || self.seeking() {
            return None;
        }
        Some(CueAction {
            document: self.document,
            generation: self.transport?.generation,
            cue_id: cue.id,
            effective_ms: cue.effective_ms,
        })
    }
    /// Held/queued activations keep their original stamp. Never renew one here.
    pub fn validate_action(&self, doc: &Document, action: CueAction) -> bool {
        self.action(doc, action.cue_id)
            .is_some_and(|current| current == action)
    }
    pub fn manual_scroll(&mut self, now_ms: u64, inactivity_seconds: u8) -> bool {
        if !(1..=30).contains(&inactivity_seconds)
            || self.last_manual_ms.is_some_and(|old| now_ms < old)
        {
            return false;
        }
        let Some(deadline) = now_ms.checked_add(u64::from(inactivity_seconds) * 1000) else {
            return false;
        };
        self.last_manual_ms = Some(now_ms);
        self.deadline_ms = Some(deadline);
        true
    }
    pub fn deadline_ms(&self) -> Option<u64> {
        self.deadline_ms
    }
    /// A single-shot deadline calls this even when the current cue has not changed.
    /// Returning a group requests one finite recenter; programmatic movement never arms a deadline.
    pub fn take_center(&mut self, now_ms: u64) -> Option<usize> {
        if let Some(deadline) = self.deadline_ms {
            if now_ms < deadline {
                return None;
            }
            self.deadline_ms = None;
            self.needs_center = true;
        }
        if !self.needs_center {
            return None;
        }
        self.needs_center = false;
        self.active_group
    }
}
