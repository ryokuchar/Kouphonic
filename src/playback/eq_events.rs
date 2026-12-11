//! Bounded application-owner lifecycle facts. No render callback or timer.
use super::s;
use crate::{application::EqOutputRetirementProof, pcm};
use std::{num::NonZeroU64, sync::Arc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EqLifecycleError {
    Busy,
    Stale,
    Capacity,
    CounterExhausted,
    UnsafeRetirement,
}
impl std::fmt::Display for EqLifecycleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "EQ lifecycle admission failed: {self:?}")
    }
}
impl std::error::Error for EqLifecycleError {}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EqReadyRole {
    Current,
    Successor,
}

#[cfg(test)]
#[path = "../../dev/tests/eq_lifecycle_mailbox.rs"]
mod tests;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct EqEventKey {
    sequence: NonZeroU64,
    epoch: NonZeroU64,
}
impl EqEventKey {
    pub(crate) fn output_epoch(self) -> NonZeroU64 {
        self.epoch
    }
    pub(crate) fn basis_revision(self) -> NonZeroU64 {
        self.sequence
    }
}
/// Constructed only from an actual original-task completion/owner join.
#[derive(Debug)]
pub(crate) struct EqOutputRetired {
    epoch: NonZeroU64,
    joined: bool,
    released: bool,
    sources: bool,
    safe: bool,
}
impl EqOutputRetired {
    pub(super) fn from_retirement(
        epoch: NonZeroU64,
        report: &s::serial::Retirement,
        owner_joined: bool,
    ) -> Self {
        Self {
            epoch,
            joined: owner_joined,
            released: report.output_released,
            sources: report.source_retired,
            safe: report.reusable(),
        }
    }
    pub(super) fn unconfirmed(epoch: NonZeroU64) -> Self {
        Self {
            epoch,
            joined: false,
            released: false,
            sources: false,
            safe: false,
        }
    }
    fn positive(&self) -> bool {
        self.joined && self.released && self.sources && self.safe
    }
}
impl EqOutputRetirementProof for EqOutputRetired {
    fn output_epoch(&self) -> NonZeroU64 {
        self.epoch
    }
    fn owner_joined(&self) -> bool {
        self.joined
    }
    fn output_released(&self) -> bool {
        self.released
    }
    fn sources_retired(&self) -> bool {
        self.sources
    }
    fn cleanup_safe(&self) -> bool {
        self.safe
    }
}
#[derive(Debug)]
pub(crate) enum EqPlaybackEventKind {
    Ready {
        role: EqReadyRole,
        ready: Box<s::Ready>,
    },
    SourceRetired {
        identity: pcm::Identity,
    },
    Promoted {
        identity: pcm::Identity,
    },
    OutputRetired {
        proof: EqOutputRetired,
    },
}
#[derive(Debug)]
pub(crate) struct EqPlaybackEvent {
    key: EqEventKey,
    kind: EqPlaybackEventKind,
    after_source: Option<pcm::Identity>,
}
impl EqPlaybackEvent {
    pub(crate) fn key(&self) -> EqEventKey {
        self.key
    }
    pub(crate) fn kind(&self) -> &EqPlaybackEventKind {
        &self.kind
    }
}
const EVENTS: usize = 6;
/// At most two shared raw Ready facts. Four additional inline lifecycle facts
/// fit the A/B retirement/promotion and one reserved output-completion slot.
#[derive(Default)]
pub(super) struct EqMailbox {
    pub(super) enabled: bool,
    events: [Option<Arc<EqPlaybackEvent>>; EVENTS],
    next: u64,
    gate: Option<NonZeroU64>,
    source_acks: [Option<pcm::Identity>; 2],
    pub(super) error: Option<EqLifecycleError>,
}
impl EqMailbox {
    pub(super) fn pending(&self) -> bool {
        self.events.iter().any(Option::is_some)
    }
    pub(super) fn blocks_successor(&self) -> bool {
        self.enabled && (self.gate.is_some() || self.error.is_some())
    }
    pub(super) fn blocks_output(&self) -> bool {
        self.enabled
            && (self.error.is_some()
                || self
                    .events
                    .iter()
                    .flatten()
                    .any(|e| matches!(e.kind, EqPlaybackEventKind::OutputRetired { .. })))
    }
    fn push(
        &mut self,
        epoch: NonZeroU64,
        kind: EqPlaybackEventKind,
        after_source: Option<pcm::Identity>,
    ) -> Result<(), EqLifecycleError> {
        if !self.enabled {
            return Ok(());
        }
        let output = matches!(kind, EqPlaybackEventKind::OutputRetired { .. });
        if self.events.iter().filter(|e| e.is_none()).count() <= usize::from(!output) {
            self.error = Some(EqLifecycleError::Capacity);
            return Err(EqLifecycleError::Capacity);
        }
        let next = self
            .next
            .checked_add(1)
            .and_then(NonZeroU64::new)
            .ok_or(EqLifecycleError::CounterExhausted)?;
        self.next = next.get();
        let slot = self.events.iter_mut().find(|e| e.is_none()).unwrap();
        *slot = Some(Arc::new(EqPlaybackEvent {
            key: EqEventKey {
                sequence: next,
                epoch,
            },
            kind,
            after_source,
        }));
        Ok(())
    }
    pub(super) fn ready(
        &mut self,
        ready: &s::Ready,
        role: EqReadyRole,
    ) -> Result<(), EqLifecycleError> {
        if !self.enabled {
            return Ok(());
        }
        if self
            .events
            .iter()
            .flatten()
            .filter(|e| matches!(e.kind, EqPlaybackEventKind::Ready { .. }))
            .count()
            >= 2
        {
            self.error = Some(EqLifecycleError::Capacity);
            return Err(EqLifecycleError::Capacity);
        }
        let epoch = NonZeroU64::new(ready.identity.output_epoch).ok_or(EqLifecycleError::Stale)?;
        self.push(
            epoch,
            EqPlaybackEventKind::Ready {
                role,
                ready: Box::new(ready.clone()),
            },
            None,
        )
    }
    pub(super) fn source_retired(
        &mut self,
        identity: pcm::Identity,
    ) -> Result<(), EqLifecycleError> {
        if !self.enabled {
            return Ok(());
        }
        let epoch = NonZeroU64::new(identity.output_epoch).ok_or(EqLifecycleError::Stale)?;
        self.gate = Some(epoch);
        self.push(epoch, EqPlaybackEventKind::SourceRetired { identity }, None)
    }
    pub(super) fn promoted(
        &mut self,
        predecessor: Option<pcm::Identity>,
        identity: pcm::Identity,
    ) -> Result<(), EqLifecycleError> {
        if !self.enabled {
            return Ok(());
        }
        let epoch = NonZeroU64::new(identity.output_epoch).ok_or(EqLifecycleError::Stale)?;
        self.gate = Some(epoch);
        self.push(
            epoch,
            EqPlaybackEventKind::Promoted { identity },
            predecessor,
        )
    }
    pub(super) fn output_retired(
        &mut self,
        proof: EqOutputRetired,
    ) -> Result<(), EqLifecycleError> {
        self.push(
            proof.epoch,
            EqPlaybackEventKind::OutputRetired { proof },
            None,
        )
    }
    /// Clean rejection before output-thread acquisition has no EQ Ready/lane to
    /// retire. Do not invent a joined owner just to produce a positive proof.
    pub(super) fn unopened(&self, epoch: NonZeroU64) -> Result<(), EqLifecycleError> {
        if self.events.iter().flatten().any(|e| e.key.epoch == epoch) {
            Err(EqLifecycleError::Stale)
        } else {
            Ok(())
        }
    }
    /// Cleanup/retirement outranks a Busy Ready. Otherwise B's Ready could block
    /// the very A cancellation completion needed to install B's context.
    pub(super) fn take(&self) -> Option<Arc<EqPlaybackEvent>> {
        self.events
            .iter()
            .flatten()
            .min_by_key(|e| {
                let priority = match e.kind {
                    EqPlaybackEventKind::OutputRetired { .. } => 0,
                    EqPlaybackEventKind::SourceRetired { .. } => 1,
                    EqPlaybackEventKind::Ready { .. } => 2,
                    EqPlaybackEventKind::Promoted { .. } => 3,
                };
                (priority, e.key.sequence)
            })
            .cloned()
    }
    /// The same event remains owned until exact ACK. Call only after I's actual
    /// success (Retired for an output, true for a source), never PendingCompiler.
    pub(super) fn ack(&mut self, key: EqEventKey) -> Result<(), EqLifecycleError> {
        let index = self
            .events
            .iter()
            .position(|e| e.as_ref().is_some_and(|e| e.key == key))
            .ok_or(EqLifecycleError::Stale)?;
        let event = self.events[index].as_ref().unwrap();
        match event.kind() {
            EqPlaybackEventKind::OutputRetired { proof } => {
                if !proof.positive() {
                    return Err(EqLifecycleError::UnsafeRetirement);
                }
                for slot in &mut self.events {
                    if slot.as_ref().is_some_and(|e| e.key.epoch == key.epoch) {
                        *slot = None;
                    }
                }
                if self.gate == Some(key.epoch) {
                    self.gate = None;
                }
                for ack in &mut self.source_acks {
                    if ack.is_some_and(|i| i.output_epoch == key.epoch.get()) {
                        *ack = None;
                    }
                }
                return Ok(());
            }
            EqPlaybackEventKind::SourceRetired { identity } => {
                let identity = *identity;
                if !self.source_acks.contains(&Some(identity)) {
                    let ack = self
                        .source_acks
                        .iter_mut()
                        .find(|i| i.is_none())
                        .ok_or(EqLifecycleError::Capacity)?;
                    *ack = Some(identity);
                }
                // Retired-before-admission Ready needs no obsolete compilation.
                for slot in &mut self.events {
                    if slot.as_ref().is_some_and(|e| {
                        matches!(&e.kind,
                        EqPlaybackEventKind::Ready { ready, .. } if ready.identity == identity)
                    }) {
                        *slot = None;
                    }
                }
            }
            EqPlaybackEventKind::Promoted { .. } => {
                let predecessor = event.after_source.ok_or(EqLifecycleError::Stale)?;
                let source_ack = self
                    .source_acks
                    .iter()
                    .position(|i| *i == Some(predecessor))
                    .ok_or(EqLifecycleError::Busy)?;
                if self.events.iter().flatten().any(|e| {
                    e.key.epoch == key.epoch
                        && matches!(
                            e.kind,
                            EqPlaybackEventKind::SourceRetired { .. }
                                | EqPlaybackEventKind::Ready { .. }
                        )
                }) {
                    return Err(EqLifecycleError::Busy);
                }
                if self.gate == Some(key.epoch) {
                    self.gate = None;
                }
                self.source_acks[source_ack] = None;
            }
            EqPlaybackEventKind::Ready { .. } => {}
        }
        self.events[index] = None;
        Ok(())
    }
}
