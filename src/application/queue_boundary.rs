//! Original Queue registration and boundary-choice work; no second source owner.
use super::*;
use crate::playback::typed_transport::boundary as b;
use crate::worker::playback_authority::BoundaryRegistrationReceipt;
use std::sync::mpsc::{Receiver, TryRecvError};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Purpose {
    Initial,
    Candidate,
    Rebind,
    Choice,
}
#[derive(Clone)]
struct Capture {
    action: u64,
    generation: u64,
    identity: crate::pcm::Identity,
    expected: b::Snapshot,
    session: Arc<b::Session>,
    policy: Arc<b::Policy>,
    word: b::PolicyWord,
}
/// Bounded opt-in chronology of the original root registration. Test only;
/// copied scalar facts do not grant, renew or retain any admission owner.
#[cfg(test)]
fn startup_registration_trace(stage: &str, capture: &Capture) {
    if std::env::var_os("KOUPHONIC_TRACE_STARTUP_CONTROL").as_deref()
        != Some(std::ffi::OsStr::new("1"))
    {
        return;
    }
    static COUNT: AtomicU64 = AtomicU64::new(0);
    if COUNT
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
            (n < 16).then_some(n + 1)
        })
        .is_err()
    {
        return;
    }
    eprintln!(
        "R130_BOUNDARY stage={stage} unix_ns={} action={} generation={} identity={:?} expected={:?} actual={:?} enabled={} physical_finished={}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos(),
        capture.action,
        capture.generation,
        capture.identity,
        capture.expected,
        capture.session.gate.snapshot(),
        capture.session.enabled(),
        capture.session.physical_finished()
    );
}
struct Pending {
    capture: Capture,
    receiver: Receiver<Result<BoundaryRegistrationReceipt, crate::worker::LibraryError>>,
}
struct Activation {
    capture: Capture,
    sql: BoundaryRegistrationReceipt,
}
struct Registered {
    capture: Capture,
    sql: BoundaryRegistrationReceipt,
    frontend: crate::application::boundary_registration::RegistrationToken,
}
struct ChoiceCapture {
    capture: Capture,
    stamp: CollectionStamp,
    predecessor: CollectionMember,
    mode: settings::RepeatMode,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ContinuationKey {
    action: u64,
    generation: u64,
    source: u64,
    member: CollectionMember,
    stamp: CollectionStamp,
    policy: b::PolicyWord,
}
// One logical boundary belongs to the consumed source, not the output's initial
// session. This record carries cancellation/presentation ownership only; the
// original SQL, source, processing and retirement lanes still admit all work.
#[derive(Clone)]
pub(super) struct ContinuationCapture {
    key: ContinuationKey,
    capture: Capture,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ContinuationProofState {
    Current,
    TerminalPublicationPending,
    Invalid,
}
enum ContinuationDecision {
    Unresolved,
    NoNextKnown(ContinuationCapture),
    Transferred,
    Exhausted,
}
struct Continuation {
    key: ContinuationKey,
    decision: ContinuationDecision,
}
pub(in crate::application) struct BoundaryChoice {
    pub member: Option<CollectionMember>,
    pub stamp: CollectionStamp,
    captured: ChoiceCapture,
    selected: CollectionState,
}
/// One bounded original Queue lineage. All facts are copied; no new source,
/// native/processing grant, report allocation or playback command is owned here.
struct TupleRestart {
    key: ContinuationKey,
    event: crate::playback::device::TerminalFailure,
    pending_operation: Option<u64>,
    announced: bool,
    successor: Option<(
        CollectionMember,
        CollectionStamp,
        crate::playback::device::TargetStamp,
    )>,
}
pub(super) const TUPLE_RESTART_INLINE_BYTES: usize = std::mem::size_of::<Option<TupleRestart>>();
#[derive(Default)]
pub(super) struct Runtime {
    pub(super) enabled: bool,
    #[cfg(test)]
    hold_activation: bool,
    #[cfg(test)]
    hold_initial_activation: bool,
    purpose: Option<Purpose>,
    selected: Option<CollectionState>,
    pending: Option<Pending>,
    activation: Option<Activation>,
    registered: Option<Registered>,
    prepared: Option<Prepared>,
    choice_capture: Option<ChoiceCapture>,
    choice: Option<BoundaryChoice>,
    successor_stamp: Option<CollectionStamp>,
    successor_origin: Option<(u64, u64, u64)>, // actual source session/membership/query admission
    rebind_wait: Option<(u64, b::Snapshot, b::PolicyWord, crate::pcm::Identity)>,
    discard: Option<crate::playback::device::CandidateDiscardTicket>,
    forced_drain_fallback: bool,
    notification_failure: Option<(u64, u64, u64, crate::playback::typed_transport::Error)>,
    continuation: Option<Continuation>,
    tuple_restart: Option<TupleRestart>,
}
impl Owner {
    /// Presentation only: defer precisely the authenticated old tuple failure
    /// while its original automatic Queue action still owns the next operation.
    /// A notice additionally requires actual content on its fresh admitted owner.
    pub(in crate::application) fn queue_tuple_change_projection(
        &mut self,
        event: &crate::playback::device::TerminalFailure,
        snapshot: &DeviceSnapshot,
    ) -> (Option<eq::PlaybackInterruptionNotice>, bool) {
        let Some(notice) = eq::completed_tuple_change_notice(event, snapshot.teardown_failure)
        else {
            return (None, false);
        };
        let proof = event.completed_tuple_change.unwrap();
        // This healthy report has only closed enum/scalar fields. Retain its
        // original Arc exactly; an unexpectedly larger future diagnostic uses
        // the ordinary error lane, without changing any playback admission.
        if event
            .detail
            .as_ref()
            .is_some_and(|d| d.len() > crate::application::TUPLE_RAW_DIAGNOSTIC_BYTES)
        {
            return (None, false);
        }

        if self
            .queues
            .boundary
            .tuple_restart
            .as_ref()
            .is_some_and(|r| r.key.generation != event.generation)
        {
            self.queues.boundary.tuple_restart = None;
        }
        if self.queues.boundary.tuple_restart.is_none() {
            let original = self.queues.boundary.continuation.as_ref().filter(|c| {
                // The fallback validates the member at the current library
                // revision before admitting the next target. A library-only
                // renewal can keep this original event pending through that cut.
                self.queue_continuation_allowed(c.key)
                    && c.key.generation == event.generation
                    && c.key.source == proof.boundary.identity.source_generation
                    && c.key.policy == proof.boundary.policy
                    && proof.boundary.identity.output_epoch == c.key.generation
                    && self.queues.target.is_some_and(|t| {
                        t.generation == c.key.generation && t.source_session == c.key.source
                    })
                    && self
                        .selected_source
                        .as_ref()
                        .is_some_and(|s| s.0.anchor.id() == c.key.member.track)
                    && (self.queues.boundary.forced_drain_fallback
                        || matches!(
                            c.decision,
                            ContinuationDecision::Unresolved | ContinuationDecision::Transferred
                        ))
                    && !matches!(
                        c.decision,
                        ContinuationDecision::NoNextKnown(_) | ContinuationDecision::Exhausted
                    )
            });
            if let Some(original) = original {
                self.queues.boundary.tuple_restart = Some(TupleRestart {
                    key: original.key,
                    event: event.clone(),
                    pending_operation: None,
                    announced: false,
                    successor: None,
                });
            }
        }
        let Some(retained) = self.queues.boundary.tuple_restart.as_ref() else {
            return (None, false);
        };
        let key = retained.key;
        let lineage = retained.event.completed_tuple_change == Some(proof)
            && key.generation == event.generation
            && self.action == key.action
            && self.shared.latest_action.load(Ordering::Acquire) == key.action
            && self.playback_intent == PlaybackIntent::Playing
            && !self.shared.closing.load(Ordering::Acquire)
            && !self.queues.shutting_down
            && !self.queues.halted
            && self.view.library_failure.is_none()
            && (self.queues.active.is_some_and(|s| {
                (s.id, s.generation, s.revision)
                    == (key.stamp.id, key.stamp.generation, key.stamp.revision)
            }) || self.queues.active.is_none()
                && self.queue_tuple_restart_original_operation(
                    key.action,
                    retained.pending_operation,
                    key.stamp,
                    key.member,
                ));
        if !lineage {
            #[cfg(test)]
            eprintln!(
                "DROP_TUPLE_LINEAGE old={} action={}/{} latest={} intent={:?} active={:?} oldstamp={:?} op={:?} phase_pending={}",
                key.generation,
                key.action,
                self.action,
                self.shared.latest_action.load(Ordering::Acquire),
                self.playback_intent,
                self.queues.active,
                key.stamp,
                retained.pending_operation,
                self.queue_tuple_restart_original_operation(
                    key.action,
                    retained.pending_operation,
                    key.stamp,
                    key.member
                )
            );
            self.queues.boundary.tuple_restart = None;
            return (None, false);
        }
        if let Some((member, stamp, target)) = retained.successor {
            let owns_successor = self.queues.active == Some(stamp)
                && stamp.library_revision == self.library.database_generation()
                && self.queues.target == Some(target)
                && self.queues.current.or(self.queues.candidate) == Some(member)
                && self
                    .selected_source
                    .as_ref()
                    .is_some_and(|s| s.0.anchor.id() == member.track)
                && target.generation != key.generation
                && target.source_session != key.source;
            if !owns_successor || snapshot.teardown_failure.is_some() {
                return (None, false);
            }
            let current_snapshot = snapshot.generation == target.generation
                && snapshot.source_session == target.source_session;
            if !current_snapshot {
                // Actual target admission and its coherent display publication
                // are distinct turns. Only the exact still-visible predecessor
                // may wait for this same pending/ready original successor.
                let pending = self.playback.as_ref().is_some_and(|p| {
                    matches!(
                        p.target_status(target),
                        crate::playback::device::TargetStatus::Pending
                            | crate::playback::device::TargetStatus::Ready {
                                desired: DesiredState::Playing,
                                ..
                            }
                    )
                });
                return (
                    None,
                    pending
                        && snapshot.generation == key.generation
                        && snapshot.source_session == key.source
                        && (snapshot.failure.is_none() || snapshot.failure == Some(event.failure)),
                );
            }
            if snapshot.failure.is_some() {
                return (None, false);
            }
            if retained.announced {
                return (Some(notice), false);
            }
            if matches!(snapshot.state, DeviceState::Playing | DeviceState::Draining)
                && snapshot.submitted_content_frames > 0
                && snapshot
                    .output
                    .as_ref()
                    .is_some_and(|output| output.buffer_frames > 0)
            {
                self.queues
                    .boundary
                    .tuple_restart
                    .as_mut()
                    .unwrap()
                    .announced = true;
                return (Some(notice), false);
            }
            return (
                None,
                matches!(
                    snapshot.state,
                    DeviceState::Opening | DeviceState::Playing | DeviceState::Draining
                ),
            );
        }
        (
            None,
            ((snapshot.generation == key.generation && snapshot.source_session == key.source)
                || self.queue_tuple_restart_retirement_matches(
                    retained.pending_operation,
                    snapshot,
                    proof,
                ))
                && (self.queues.boundary.continuation.as_ref().is_some_and(|c| {
                    c.key == key && matches!(c.decision, ContinuationDecision::Unresolved)
                }) || self.queues.boundary.forced_drain_fallback
                    || self
                        .queue_automatic_restart_pending(key.action, retained.pending_operation)),
        )
    }
    pub(in crate::application) fn queue_retained_tuple_event(
        &self,
    ) -> Option<crate::playback::device::TerminalFailure> {
        self.queues
            .boundary
            .tuple_restart
            .as_ref()
            .map(|r| r.event.clone())
    }
    pub(super) fn queue_tuple_restart_bind_operation(
        &mut self,
        action: u64,
        operation: u64,
        stamp: CollectionStamp,
        predecessor: CollectionMember,
        mode: settings::RepeatMode,
    ) {
        #[cfg(test)]
        if let Some(player) = self.playback.as_ref() {
            eprintln!(
                "ORIGINAL_TUPLE_OPERATION operation={operation} action={action} predecessor={predecessor:?} report={}",
                player.test_terminal_retirement_diagnostic()
            );
        }
        if let (Some(event), Some(snapshot)) = (
            self.playback.as_ref().and_then(|p| p.terminal_failure()),
            self.view.playback.clone(),
        ) {
            let _ = self.queue_tuple_change_projection(&event, &snapshot);
        }
        let Some(retained) = self.queues.boundary.tuple_restart.as_mut() else {
            return;
        };
        let expected_mode = match retained.key.policy.mode() {
            1 => settings::RepeatMode::Queue,
            2 => settings::RepeatMode::One,
            _ => settings::RepeatMode::Off,
        };
        if retained.key.action == action
            && retained.key.member == predecessor
            && retained.key.stamp == stamp
            && expected_mode == mode
            && action == self.shared.latest_action.load(Ordering::Acquire)
        {
            retained.pending_operation = Some(operation);
        }
    }
    pub(super) fn queue_tuple_restart_admitted(
        &mut self,
        member: CollectionMember,
        stamp: CollectionStamp,
        target: crate::playback::device::TargetStamp,
        action: u64,
        automatic: bool,
    ) {
        let Some(retained) = self.queues.boundary.tuple_restart.as_mut() else {
            return;
        };
        if automatic
            && action == retained.key.action
            && action == self.shared.latest_action.load(Ordering::Acquire)
            && (stamp.id, stamp.generation, stamp.revision)
                == (
                    retained.key.stamp.id,
                    retained.key.stamp.generation,
                    retained.key.stamp.revision,
                )
            && stamp.library_revision == self.library.database_generation()
            && target.generation != retained.key.generation
            && target.source_session != retained.key.source
        {
            retained.successor = Some((member, stamp, target));
        } else {
            #[cfg(test)]
            eprintln!(
                "DROP_TUPLE_ADMISSION automatic={automatic} action={action}/{} latest={} stamp={stamp:?} old={:?} target={target:?} oldgen={} oldsource={} library={}",
                retained.key.action,
                self.shared.latest_action.load(Ordering::Acquire),
                retained.key.stamp,
                retained.key.generation,
                retained.key.source,
                self.library.database_generation()
            );
            self.queues.boundary.tuple_restart = None;
        }
    }
    #[cfg(test)]
    pub(in crate::application) fn queue_tuple_notice_test_state(
        &self,
    ) -> Option<(u64, bool, Option<u64>)> {
        self.queues
            .boundary
            .tuple_restart
            .as_ref()
            .map(|r| (r.key.generation, r.successor.is_some(), r.pending_operation))
    }
    #[cfg(test)]
    pub(super) fn queue_continuation_test_proof(&self) -> Option<ContinuationCapture> {
        self.queues.boundary.continuation.as_ref().and_then(|c| {
            if let ContinuationDecision::NoNextKnown(proof) = &c.decision {
                Some(proof.clone())
            } else {
                None
            }
        })
    }
    #[cfg(test)]
    pub(super) fn queue_continuation_test_proof_state(
        &self,
        proof: &ContinuationCapture,
        snapshot: &DeviceSnapshot,
    ) -> &'static str {
        match self.queue_continuation_proof_state(proof, snapshot) {
            ContinuationProofState::Current => "current",
            ContinuationProofState::TerminalPublicationPending => "terminal-publication-pending",
            ContinuationProofState::Invalid => "invalid",
        }
    }
    #[cfg(test)]
    pub(in crate::application) fn queue_continuation_test_observation(
        &self,
    ) -> Option<(u64, u64, CollectionMember, &'static str)> {
        self.queues.boundary.continuation.as_ref().map(|c| {
            (
                c.key.generation,
                c.key.source,
                c.key.member,
                match c.decision {
                    ContinuationDecision::Unresolved => "unresolved",
                    ContinuationDecision::NoNextKnown(_) => "no-next-known",
                    ContinuationDecision::Transferred => "transferred",
                    ContinuationDecision::Exhausted => "exhausted",
                },
            )
        })
    }
    fn queue_continuation_allowed(&self, key: ContinuationKey) -> bool {
        self.queues.boundary.enabled
            && self.playback_intent == PlaybackIntent::Playing
            && self.action == key.action
            && self.shared.latest_action.load(Ordering::Acquire) == key.action
            && !self.shared.closing.load(Ordering::Acquire)
            && !self.queues.shutting_down
            && !self.queues.halted
            && self.view.library_failure.is_none()
            && self.queues.active.is_some_and(|s| {
                s.id == key.stamp.id
                    && s.generation == key.stamp.generation
                    && s.revision == key.stamp.revision
            })
            && self.queues.current.or(self.queues.candidate) == Some(key.member)
    }
    pub(super) fn queue_terminal_boundary(
        &self,
        snapshot: &DeviceSnapshot,
    ) -> Option<crate::playback::device::TerminalBoundaryReceipt> {
        if !matches!(snapshot.state, DeviceState::Ended | DeviceState::Error)
            || snapshot.teardown_failure.is_some()
        {
            return None;
        }
        self.playback
            .as_ref()?
            .terminal_boundary_receipt()
            .filter(|r| {
                r.retirement.retired_generation == snapshot.generation
                    && r.identity.source_generation == snapshot.source_session
            })
    }
    pub(in crate::application) fn queue_continuation_observe(&mut self, snapshot: &DeviceSnapshot) {
        let Some(member) = self.queues.current.or(self.queues.candidate) else {
            return;
        };
        if self
            .selected_source
            .as_ref()
            .is_none_or(|s| s.0.anchor.id() != member.track)
        {
            return;
        }
        self.queue_continuation_bind(member, snapshot);
    }
    pub(super) fn queue_continuation_bind(
        &mut self,
        member: CollectionMember,
        snapshot: &DeviceSnapshot,
    ) {
        let Some(stamp) = self.queues.active else {
            return;
        };
        // Preserve the original proof through the renderer's closed-gate /
        // policy-store cut. A later Saved word belongs to a future boundary;
        // it cannot replace this exact frozen owner before halt/join completes.
        let retained = self.queues.boundary.continuation.as_ref().and_then(|c| {
            if let ContinuationDecision::NoNextKnown(proof) = &c.decision {
                let state = self.queue_continuation_proof_state(proof, snapshot);
                (proof.key.member == member && state != ContinuationProofState::Invalid)
                    .then_some(proof.key.policy)
            } else {
                None
            }
        });
        let terminal = self.queue_terminal_boundary(snapshot);
        let policy = if matches!(snapshot.state, DeviceState::Ended | DeviceState::Error) {
            terminal.map(|r| r.policy)
        } else {
            retained.or_else(|| self.queues.repeat_policy.as_ref().map(|p| p.load()))
        };
        let Some(policy) = policy else { return };
        let key = ContinuationKey {
            action: self.action,
            generation: snapshot.generation,
            source: snapshot.source_session,
            member,
            stamp,
            policy,
        };
        // Retained global Playing intent also exists at genuine final EOF.
        // A newer stopped Queue selection cannot turn that old terminal source
        // into a new automatic operation. Require an original current owner.
        let admitted = self
            .queues
            .boundary
            .continuation
            .as_ref()
            .is_some_and(|c| c.key.action == key.action && c.key.generation == key.generation)
            || self.queues.boundary.registered.as_ref().is_some_and(|r| {
                r.capture.action == key.action && r.capture.generation == key.generation
            })
            || self
                .queues
                .job
                .as_ref()
                .is_some_and(|j| j.action == key.action && j.desired == DesiredState::Playing);
        if !admitted
            || !self.queue_continuation_allowed(key)
            || (terminal.is_none()
                && (!matches!(snapshot.state, DeviceState::Playing | DeviceState::Draining)
                    || snapshot.failure.is_some()))
            || snapshot.teardown_failure.is_some()
        {
            return;
        }
        if self
            .queues
            .boundary
            .continuation
            .as_ref()
            .is_none_or(|c| c.key != key)
        {
            let settled = self.queues.boundary.continuation.as_ref().is_some_and(|c| {
                c.key.action == key.action
                    && c.key.generation == key.generation
                    && c.key.source == key.source
                    && c.key.member == key.member
                    && matches!(c.decision, ContinuationDecision::Exhausted)
            });
            self.queues.boundary.continuation = Some(Continuation {
                key,
                decision: if settled {
                    ContinuationDecision::Exhausted
                } else {
                    ContinuationDecision::Unresolved
                },
            });
        }
        let proof_state = self.queues.boundary.continuation.as_ref().and_then(|c| {
            if let ContinuationDecision::NoNextKnown(proof) = &c.decision {
                Some(self.queue_continuation_proof_state(proof, snapshot))
            } else {
                None
            }
        });
        match proof_state {
            Some(ContinuationProofState::Invalid) => {
                self.queues.boundary.continuation.as_mut().unwrap().decision =
                    ContinuationDecision::Unresolved;
            }
            Some(ContinuationProofState::Current) if snapshot.state == DeviceState::Ended => {
                self.queues.boundary.continuation.as_mut().unwrap().decision =
                    ContinuationDecision::Exhausted;
            }
            // Pending owns the proof only. It grants no exhaustion, fallback,
            // source/output admission or original-retirement acknowledgment.
            _ => (),
        }
    }
    fn queue_continuation_proof_state(
        &self,
        proof: &ContinuationCapture,
        snapshot: &DeviceSnapshot,
    ) -> ContinuationProofState {
        if !self.queue_continuation_allowed(proof.key)
            || Some(proof.key.stamp) != self.queues.active
            || proof.key.stamp.library_revision != self.library.database_generation()
            || proof.key.source != snapshot.source_session
            || proof.key.generation != snapshot.generation
        {
            return ContinuationProofState::Invalid;
        }
        // Observe one gate version before its policy receipt. ClosedAtTerminal
        // is irreversible and only the original renderer publishes that receipt.
        let gate = proof.capture.session.gate.snapshot();
        if proof.capture.expected.authorization() != gate.authorization() {
            return ContinuationProofState::Invalid;
        }
        if snapshot.state == DeviceState::Ended {
            return if self
                .playback
                .as_ref()
                .and_then(|p| p.terminal_boundary_receipt())
                .is_some_and(|r| {
                    r.policy == proof.capture.word
                        && r.identity.source_generation == proof.key.source
                        && r.retirement.retired_generation == proof.key.generation
                }) {
                ContinuationProofState::Current
            } else {
                ContinuationProofState::Invalid
            };
        }
        if gate.state() == b::State::ClosedAtTerminal {
            return match proof.capture.session.observed_terminal_policy() {
                Some(word) if word == proof.capture.word => ContinuationProofState::Current,
                Some(_) => ContinuationProofState::Invalid,
                None => ContinuationProofState::TerminalPublicationPending,
            };
        }
        // A physical drain can advance the same authorization before closing
        // at the last consumed frame. It does not change the SQL no-next fact.
        let same_cut = gate == proof.capture.expected
            || (gate.state() == b::State::PolicyDraining
                && matches!(proof.capture.expected.state(), b::State::Ineligible | b::State::Eligible));
        if same_cut && proof.capture.policy.load() == proof.capture.word {
            ContinuationProofState::Current
        } else {
            ContinuationProofState::Invalid
        }
    }
    pub(super) fn queue_continuation_capture(&mut self) -> Option<ContinuationCapture> {
        if !self.queues.boundary.enabled {
            return None;
        }
        let capture = self.queue_boundary_capture()?;
        let member = self.queues.current.or(self.queues.candidate)?;
        let key = ContinuationKey {
            action: capture.action,
            generation: capture.generation,
            source: capture.identity.source_generation,
            member,
            stamp: self.queues.active?,
            policy: capture.word,
        };
        self.queue_continuation_allowed(key)
            .then_some(ContinuationCapture { key, capture })
    }
    pub(super) fn queue_continuation_no_next(&mut self) {
        let Some(proof) = self
            .queues
            .job
            .as_ref()
            .and_then(|j| j.continuation_capture.clone())
        else {
            return;
        };
        if Some(proof.key.stamp) != self.queues.active
            || proof.key.stamp.library_revision != self.library.database_generation()
            || !self.queue_boundary_capture_current(&proof.capture)
            || !self.queue_continuation_allowed(proof.key)
        {
            return;
        }
        self.queues.boundary.continuation = Some(Continuation {
            key: proof.key,
            decision: ContinuationDecision::NoNextKnown(proof),
        });
    }
    pub(super) fn queue_continuation_pending(&self) -> bool {
        self.queues.boundary.continuation.as_ref().is_some_and(|c| {
            self.queue_continuation_allowed(c.key)
                && match c.decision {
                    ContinuationDecision::Unresolved => true,
                    ContinuationDecision::Transferred => {
                        self.queue_automatic_restart_pending(c.key.action, None)
                    }
                    _ => false,
                }
                && self.view.playback.as_ref().is_some_and(|s| {
                    s.source_session == c.key.source
                        && s.generation == c.key.generation
                        && s.teardown_failure.is_none()
                        && match s.state {
                            DeviceState::Playing
                            | DeviceState::Draining
                            | DeviceState::Opening
                            | DeviceState::StoppingIO => s.failure.is_none(),
                            DeviceState::Ended | DeviceState::Error => {
                                self.queue_terminal_boundary(s).is_some()
                            }
                            _ => false,
                        }
                })
        })
    }
    pub(super) fn queue_continuation_needs_resolution(&self) -> bool {
        self.queues.boundary.continuation.as_ref().is_some_and(|c| {
            self.queue_continuation_allowed(c.key)
                && matches!(c.decision, ContinuationDecision::Unresolved)
        })
    }
    pub(super) fn queue_continuation_ended(&self) -> bool {
        self.queues.boundary.continuation.as_ref().is_some_and(|c| {
            self.queue_continuation_allowed(c.key)
                && matches!(
                    c.decision,
                    ContinuationDecision::NoNextKnown(_) | ContinuationDecision::Exhausted
                )
                && self.view.playback.as_ref().is_some_and(|s| {
                    s.state == DeviceState::Ended
                        && s.generation == c.key.generation
                        && s.source_session == c.key.source
                })
        })
    }
    pub(super) fn queue_continuation_transferred(&mut self) {
        if let Some(c) = &mut self.queues.boundary.continuation {
            c.decision = ContinuationDecision::Transferred;
        }
        self.queues.boundary.forced_drain_fallback = false;
    }
    pub(super) fn queue_continuation_exhausted(&mut self) {
        if self
            .queues
            .job
            .as_ref()
            .is_none_or(|j| j.action != self.shared.latest_action.load(Ordering::Acquire))
        {
            if let Some(job) = &mut self.queues.job {
                job.cancelled = true;
            }
            self.queues.phase = Phase::Done;
            return;
        }
        if let Some(c) = &mut self.queues.boundary.continuation {
            c.decision = ContinuationDecision::Exhausted;
        }
        self.queues.effective = DesiredState::Stopped;
        if let Some(job) = &mut self.queues.job {
            job.desired = DesiredState::Stopped;
        }
        self.queues.phase = Phase::Done;
    }
    #[cfg(test)]
    pub(in crate::application) fn queue_boundary_test_candidate_registration(&self) -> bool {
        self.queues.boundary.purpose == Some(Purpose::Candidate)
            && self.queues.boundary.activation.is_some()
            && self.queues.boundary.prepared.is_some()
    }
    #[cfg(test)]
    pub(in crate::application) fn queue_boundary_test_hold_activation(&mut self, hold: bool) {
        self.queues.boundary.hold_activation = hold;
    }
    #[cfg(test)]
    pub(in crate::application) fn queue_boundary_test_hold_initial_activation(&mut self, hold: bool) {
        self.queues.boundary.hold_initial_activation = hold;
    }
    #[cfg(test)]
    pub(in crate::application) fn queue_boundary_test_candidate_token(
        &self,
    ) -> Option<(
        Arc<b::Session>,
        crate::worker::playback_authority::BoundaryRegistrationToken,
    )> {
        self.queues
            .boundary
            .activation
            .as_ref()
            .map(|a| (a.capture.session.clone(), a.sql.token))
    }
    #[cfg(test)]
    pub(in crate::application) fn queue_boundary_test_registered_token(
        &self,
    ) -> Option<(
        Arc<b::Session>,
        crate::worker::playback_authority::BoundaryRegistrationToken,
    )> {
        self.queues
            .boundary
            .registered
            .as_ref()
            .map(|r| (r.capture.session.clone(), r.sql.token))
    }
    #[cfg(test)]
    pub(in crate::application) fn queue_boundary_wait_diagnostic(&self) -> String {
        let r = &self.queues.boundary;
        let player = self.playback.as_ref();
        format!(
            "phase={:?} action={}/{} intent={:?} effective={:?} job={} waiting={:?} commands={} current={:?} candidate={:?} successor={:?} target={:?} dirty={} purpose={:?} pending={} activation={} registered={} prepared={} choice={} capture={} discard={:?} status={:?} forced={} used={:?} source={} successor_source={} projection={:?} source_projection={:?} policy={:?} gate={:?} terminal={:?} lifecycle={} snapshot={:?}; {}; registered_terminal={:?} core_terminal={:?}",
            self.queues.phase,
            self.action,
            self.shared.latest_action.load(Ordering::Acquire),
            self.playback_intent,
            self.queues.effective,
            self.queues.job.is_some(),
            self.queues.waiting,
            self.queues.commands.len(),
            self.queues.current,
            self.queues.candidate,
            self.queues.successor,
            self.queues.target,
            self.queues.library_dirty,
            r.purpose,
            r.pending.is_some(),
            r.activation.is_some(),
            r.registered.is_some(),
            r.prepared.is_some(),
            r.choice.is_some(),
            r.choice_capture.is_some(),
            r.discard,
            r.discard
                .and_then(|t| player.map(|p| p.successor_discard_status(t))),
            r.forced_drain_fallback,
            self.queues.terminal_boundary_used,
            self.source.is_some(),
            self.successor.is_some(),
            self.successor_projection
                .as_ref()
                .map(|p| (p.epoch, p.session)),
            self.selected_source.as_ref().map(|s| s.0.anchor.id()),
            self.queues.repeat_policy.as_ref().map(|p| p.load()),
            player
                .and_then(|p| p.boundary_handle())
                .map(|s| (s.gate.snapshot(), s.physical_finished())),
            player.and_then(|p| p.terminal_boundary_receipt()),
            player.is_some_and(|p| p.eq_lifecycle_pending()),
            player.map(|p| p.snapshot()),
            self.eq_boundary_wait_diagnostic(),
            r.registered.as_ref().map(|r| (
                r.capture.session.gate.snapshot(),
                r.capture.session.observed_terminal_policy(),
                r.capture.session.physical_finished()
            )),
            player.map(|p| p.test_terminal_retirement_diagnostic())
        )
    }
    #[cfg(test)]
    pub(in crate::application) fn queue_boundary_test_rebind_source(&self) -> Option<u64> {
        self.queues.boundary.rebind_wait.map(|v| v.0)
    }
    /// Enable the reviewed original Queue boundary path before first admission.
    /// Production calls this after successful saved EQ coordination.
    pub(in crate::application) fn enable_queue_boundary_runtime(&mut self) {
        self.queues.boundary.enabled = true;
    }
    #[cfg(test)]
    pub(in crate::application) fn use_legacy_raw_source_fixture(&mut self) {
        let runtime = &mut self.queues.boundary;
        assert!(self.playback.is_none() && self.retiring.is_none());
        assert!(
            runtime.pending.is_none()
                && runtime.activation.is_none()
                && runtime.registered.is_none()
                && runtime.prepared.is_none()
                && runtime.discard.is_none()
                && runtime.purpose.is_none()
        );
        // A synthetic raw DevicePlayback does not construct Queue registration.
        // This pre-start fixture choice cannot retire or erase an actual owner.
        runtime.enabled = false;
    }
    fn queue_boundary_capture_current(&self, c: &Capture) -> bool {
        self.action == c.action
            && self.shared.latest_action.load(Ordering::Acquire) == c.action
            && !self.shared.closing.load(Ordering::Acquire)
            && self.playback_intent == PlaybackIntent::Playing
            && c.policy.load() == c.word
            && self
                .selected_source
                .as_ref()
                .and_then(|source| {
                    self.playback
                        .as_ref()
                        .and_then(|p| p.capture_boundary_predecessor(&source.0))
                })
                .is_some_and(|(session, identity, expected)| {
                    Arc::ptr_eq(&session, &c.session)
                        && identity == c.identity
                        && expected == c.expected
                })
    }
    fn queue_boundary_capture(&mut self) -> Option<Capture> {
        let source = self.selected_source.as_ref()?;
        let player = self.playback.as_ref()?;
        let (session, identity, expected) = player.capture_boundary_predecessor(&source.0)?;
        let generation = player.snapshot().generation;
        let policy = self.queue_repeat_policy().ok()?;
        let word = policy.load();
        let captured = Capture {
            action: self.action,
            generation,
            identity,
            expected,
            session,
            policy,
            word,
        };
        self.queue_boundary_capture_current(&captured)
            .then_some(captured)
    }
    pub(super) fn queue_boundary_start_initial(&mut self) {
        self.queues.boundary.purpose = Some(Purpose::Initial);
        self.queues.boundary.selected = None;
        self.queues.phase = Phase::BoundaryState;
    }
    pub(super) fn queue_boundary_response(
        &mut self,
        phase: Phase,
        result: Result<&S, &crate::worker::LibraryError>,
    ) {
        let result = match result {
            Ok(r) => r,
            Err(error) => {
                self.fail(&format!("Boundary proof read refused: {error}"));
                self.queue_boundary_abandon();
                return;
            }
        };
        match (phase, result) {
            (Phase::BoundaryState, S::State(selected)) => {
                if selected.selected_queue.map(CollectionId::Queue)
                    != self.queues.active.map(|s| s.id)
                {
                    self.queue_boundary_abandon();
                    return;
                }
                self.queues.boundary.selected = Some(*selected);
                self.queues.phase = Phase::BoundarySummary;
            }
            (Phase::BoundarySummary, S::Summary(summary)) => {
                let fresh = summary.view().stamp();
                let Some(old) = self.queues.active else {
                    self.queue_boundary_abandon();
                    return;
                };
                if (old.id, old.generation, old.revision)
                    != (fresh.id, fresh.generation, fresh.revision)
                    || fresh.library_revision != self.library.database_generation()
                {
                    self.queue_boundary_abandon();
                    return;
                }
                if self.queues.boundary.purpose == Some(Purpose::Choice) {
                    let Some(choice) = self.queues.boundary.choice_capture.as_ref() else {
                        self.queue_boundary_abandon();
                        return;
                    };
                    if !self.queue_boundary_capture_current(&choice.capture) {
                        self.queue_boundary_abandon();
                        return;
                    }
                    let job = self.queues.job.as_mut().unwrap();
                    job.destination = Some(fresh);
                    job.after = Some(choice.predecessor.ordinal);
                    job.repeat_mode = choice.mode;
                    if choice.mode == settings::RepeatMode::One {
                        let member = choice.predecessor;
                        self.queue_boundary_choice_resolved(Some(member), fresh);
                    } else {
                        self.queues.phase = Phase::Neighbor;
                    }
                    return;
                }
                self.queues.active = Some(fresh);
                self.refresh_playback_snapshot();
                let Some(selected) = self.queues.boundary.selected else {
                    self.queue_boundary_abandon();
                    return;
                };
                let prepared = self.queues.boundary.prepared.take();
                let original = self.successor_projection.take();
                let candidate = if self.queues.boundary.purpose == Some(Purpose::Candidate) {
                    prepared
                        .as_ref()
                        .and_then(|p| p.result.as_ref().ok().map(|v| &v.0))
                } else if self.queues.boundary.purpose == Some(Purpose::Rebind) {
                    original.as_ref().map(|p| &p.source)
                } else {
                    None
                };
                let bundle = self.queue_boundary_registration(selected, candidate);
                self.queues.boundary.prepared = prepared;
                self.successor_projection = original;
                let bundle = match bundle {
                    Ok(v) => v,
                    Err(_) => {
                        self.queue_boundary_abandon();
                        return;
                    }
                };
                let captured = Capture {
                    action: bundle.action,
                    generation: bundle.generation,
                    identity: bundle.identity,
                    expected: bundle.expected,
                    session: bundle.session,
                    policy: bundle.policy,
                    word: bundle.policy_word,
                };
                // A completed choice cannot adopt a later serial/mode simply
                // because its native registration has not started yet.
                if let Some(choice) = self.queues.boundary.choice_capture.as_ref()
                    && (choice.capture.expected != captured.expected
                        || choice.capture.word != captured.word
                        || choice.capture.identity != captured.identity
                        || choice.capture.action != captured.action)
                {
                    self.queue_boundary_abandon();
                    return;
                }
                let accepted = self.playback.as_ref().unwrap().register_boundary_proof(
                    bundle.generation,
                    bundle.identity,
                    bundle.expected,
                    bundle.track,
                    bundle.facts,
                    bundle.proof,
                );
                match accepted {
                    Ok((notification, receiver)) => {
                        #[cfg(test)]
                        startup_registration_trace("decoder-registration-accepted", &captured);
                        if let Some(error) = notification.notification_error {
                            self.queues.boundary.notification_failure.get_or_insert((
                                captured.generation,
                                captured.identity.source_generation,
                                captured.expected.authorization(),
                                error,
                            ));
                            self.fail(&format!("Boundary registration accepted with notification failure: {error:?}; its original completion remains owned."));
                        }
                        self.queues.boundary.pending = Some(Pending {
                            capture: captured,
                            receiver,
                        });
                        self.queues.phase = Phase::BoundaryRegister;
                    }
                    Err(_) => self.queue_boundary_abandon(),
                }
            }
            _ => self.queue_boundary_abandon(),
        }
    }
    fn queue_boundary_abandon(&mut self) {
        // Only call before original registration admission, or after its exact
        // completion has been drained. Never drop an accepted unknown receiver.
        debug_assert!(self.queues.boundary.pending.is_none());
        // This original successful preparation has not entered the native
        // continuation lane. Abandon its expired proof/pin, but retain the
        // obligation to resolve the boundary afresh after actual safe EOF.
        // Off still advances to an ordinary next member; it must not lose that
        // obligation merely because A retired during registration.
        if self.queues.boundary.purpose == Some(Purpose::Candidate)
            && self.action == self.shared.latest_action.load(Ordering::Acquire)
            && self.playback_intent == PlaybackIntent::Playing
            && self
                .queues
                .boundary
                .prepared
                .as_ref()
                .is_some_and(|p| p.epoch == self.epoch && p.result.is_ok())
        {
            self.queues.boundary.forced_drain_fallback = true;
        }
        self.queues.boundary.choice_capture = None;
        self.queues.boundary.choice = None;
        self.queues.boundary.prepared = None;
        self.successor = None;
        self.queues.boundary.selected = None;
        self.queues.library_dirty = true;
        let initial = self.queues.boundary.purpose.take() == Some(Purpose::Initial);
        if initial
            && self
                .playback
                .as_ref()
                .and_then(|p| p.boundary_handle())
                .is_some_and(|s| s.physical_finished())
        {
            // A setup proof missed its original window before first Start.
            // Cancel that original task truthfully; do not leave the startup
            // gate waiting forever or refresh the expired task into eligibility.
            if let Some(player) = self.playback.as_mut() {
                let _ = player.pause();
            }
            self.playback_intent = PlaybackIntent::Paused;
            self.queues.effective = DesiredState::Paused;
            self.view.queues.restored = false;
            if let Some(job) = self.queues.job.as_mut() {
                job.failed = true;
            }
            self.fail("Initial boundary proof missed the original preparation window; playback paused before Start.");
            self.queues.phase = Phase::Done;
        } else {
            self.queues.phase = if initial { Phase::Target } else { Phase::Done };
        }
    }
    pub(super) fn queue_boundary_progress(&mut self) -> bool {
        if !self.queues.boundary.enabled {
            return false;
        }
        self.queue_boundary_whole_retirement();
        if let Some((source, expected, word, identity)) = self.queues.boundary.rebind_wait {
            let current = self.queues.boundary.registered.as_ref().is_some_and(|r| {
                r.capture.expected == expected
                    && r.capture.word == word
                    && r.capture.identity == identity
                    && !r.capture.session.physical_finished()
                    && self.queue_boundary_capture_current(&r.capture)
            }) && self
                .successor_projection
                .as_ref()
                .is_some_and(|p| p.session == source);
            if !current {
                self.queues.boundary.rebind_wait = None;
            }
        }
        if let Some(pending) = self.queues.boundary.pending.take() {
            match pending.receiver.try_recv() {
                Err(TryRecvError::Empty) => {
                    self.queues.boundary.pending = Some(pending);
                    return true;
                }
                Ok(Ok(sql)) => {
                    #[cfg(test)]
                    startup_registration_trace("original-sql-proof-received", &pending.capture);
                    if self.queue_boundary_capture_current(&pending.capture) {
                        self.queues.boundary.activation = Some(Activation {
                            capture: pending.capture,
                            sql,
                        });
                    } else {
                        #[cfg(test)]
                        startup_registration_trace("sql-proof-capture-superseded", &pending.capture);
                        self.library
                            .playback_authority()
                            .retire_owned_boundary(&pending.capture.session, sql.token);
                        self.queue_boundary_abandon();
                    }
                }
                Ok(Err(_)) | Err(TryRecvError::Disconnected) => self.queue_boundary_abandon(),
            }
        }
        #[cfg(test)]
        if self.queues.boundary.activation.is_some()
            && (self.queues.boundary.hold_activation
                || self.queues.boundary.hold_initial_activation
                    && self.queues.boundary.purpose == Some(Purpose::Initial))
        {
            return true;
        }
        if let Some(activation) = self.queues.boundary.activation.take() {
            let capture = activation.capture;
            if !self.queue_boundary_capture_current(&capture) {
                #[cfg(test)]
                startup_registration_trace("frontend-capture-superseded", &capture);
                self.library
                    .playback_authority()
                    .retire_owned_boundary(&capture.session, activation.sql.token);
                self.queue_boundary_abandon();
                return false;
            }
            let token = self.shared.register_and_activate_boundary(
                capture.generation,
                capture.action,
                &capture.session,
                capture.expected,
                capture.policy.clone(),
                capture.word,
            );
            match token {
                Ok(frontend) => {
                    #[cfg(test)]
                    startup_registration_trace("frontend-activation-committed", &capture);
                    // T notifies the original bound output as part of accepted
                    // activation. Read its exact result only after Shared's
                    // command/registration guards have been released. This is
                    // not a reason to replay the committed SQL/frontend cut.
                    let activation_notification_error =
                        capture.session.activation_notification_error();
                    if let Some(error) = activation_notification_error {
                        self.queues.boundary.notification_failure.get_or_insert((
                            capture.generation,
                            capture.identity.source_generation,
                            capture.expected.authorization(),
                            error,
                        ));
                    }
                    let purpose = self.queues.boundary.purpose.take();
                    // Exact previous retirement cannot erase either renewed
                    // owner. These old tokens deliberately fail after renewal.
                    self.queue_boundary_retire_registration();
                    self.queues.boundary.registered = Some(Registered {
                        capture,
                        sql: activation.sql,
                        frontend,
                    });
                    self.queues.boundary.choice_capture = None;
                    if let Some(error) = activation_notification_error {
                        // Keep the new Registered owner/token through actual
                        // original task retirement. Pause only requests that
                        // task's cancellation/release; it invents no join/ACK.
                        let pause_error = self.playback.as_mut().and_then(|p| p.pause().err());
                        self.playback_intent = PlaybackIntent::Paused;
                        self.queues.effective = DesiredState::Paused;
                        self.view.queues.restored = false;
                        if let Some(job) = self.queues.job.as_mut() {
                            job.failed = true;
                        }
                        self.queues.phase = Phase::Done;
                        self.fail(&format!(
                            "Boundary activation was committed, but its original output notification failed: {error:?}; playback retirement remains owned. Pause notification: {pause_error:?}."
                        ));
                        return false;
                    }
                    match purpose {
                        Some(Purpose::Initial) => self.queues.phase = Phase::Target,
                        Some(Purpose::Candidate) => self.queue_boundary_publish_candidate(),
                        Some(Purpose::Rebind) => self.queue_boundary_publish_rebind(),
                        _ => self.queues.phase = Phase::Done,
                    }
                }
                Err(_) => {
                    #[cfg(test)]
                    startup_registration_trace("frontend-activation-refused", &capture);
                    self.library
                        .playback_authority()
                        .retire_owned_boundary(&capture.session, activation.sql.token);
                    self.queue_boundary_abandon();
                }
            }
        }
        if self.queues.phase == Phase::Idle
            && self.queues.job.is_none()
            && self.queues.commands.is_empty()
            && self.action == self.shared.latest_action.load(Ordering::Acquire)
            && !self.shared.closing.load(Ordering::Acquire)
            && !self.queues.library_dirty
        {
            if self.queues.boundary.choice.is_some() {
                self.queue_boundary_apply_choice();
            } else if self.queues.boundary.prepared.is_some() {
                self.queue_start_job(self.action, Intent::Boundary);
                self.queues.boundary.purpose = Some(Purpose::Candidate);
                self.queues.phase = Phase::BoundaryState;
            } else if self.queues.boundary.choice.is_none()
                && self.queues.boundary.discard.is_none()
                && self.queues.boundary.rebind_wait.is_none()
                && self.successor_projection.is_some()
                && let Some(capture) = self.queue_boundary_capture()
                && matches!(
                    capture.expected.state(),
                    b::State::Ineligible | b::State::PolicyDraining
                )
                && let (Some(stamp), Some(predecessor)) = (
                    self.queues.active,
                    self.queues.current.or(self.queues.candidate),
                )
            {
                let mode = match capture.word.mode() {
                    1 => settings::RepeatMode::Queue,
                    2 => settings::RepeatMode::One,
                    _ => settings::RepeatMode::Off,
                };
                self.queue_start_job(self.action, Intent::Boundary);
                self.queues.boundary.purpose = Some(Purpose::Choice);
                self.queues.boundary.choice_capture = Some(ChoiceCapture {
                    capture,
                    stamp,
                    predecessor,
                    mode,
                });
                self.queues.phase = Phase::BoundaryState;
            }
        }
        false
    }
    pub(super) fn queue_boundary_is_choice(&self) -> bool {
        self.queues.boundary.purpose == Some(Purpose::Choice)
            && self
                .queues
                .job
                .as_ref()
                .is_some_and(|job| matches!(job.intent, Intent::Boundary))
    }
    pub(super) fn queue_boundary_choice_refused(&mut self) {
        self.queue_boundary_abandon();
    }
    pub(super) fn queue_boundary_neighbor(&mut self, step: &crate::collections::NeighborStep) {
        let Some(choice) = self.queues.boundary.choice_capture.as_ref() else {
            self.queue_boundary_abandon();
            return;
        };
        if !self.queue_boundary_capture_current(&choice.capture) {
            self.queue_boundary_abandon();
            return;
        }
        let stamp = self.queues.job.as_ref().unwrap().destination.unwrap();
        if let Some(member) = step.member {
            self.queue_boundary_choice_resolved(Some(member), stamp);
        } else if let Some(after) = step.next_after {
            self.queues.job.as_mut().unwrap().after = Some(after);
        } else {
            let job = self.queues.job.as_mut().unwrap();
            if choice.mode == settings::RepeatMode::Queue && !job.wrapped && job.after.is_some() {
                job.wrapped = true;
                job.after = None;
            } else {
                self.queue_boundary_choice_resolved(None, stamp);
            }
        }
    }
    fn queue_boundary_apply_choice(&mut self) {
        let Some(choice) = self.queues.boundary.choice.take() else {
            return;
        };
        if !self.queue_boundary_capture_current(&choice.captured.capture)
            || self.queues.active != Some(choice.captured.stamp)
            || self.queues.current.or(self.queues.candidate) != Some(choice.captured.predecessor)
        {
            return;
        }
        let same = self.queues.successor == choice.member
            && choice.member.is_some()
            && self.queues.boundary.successor_stamp.is_some_and(|old| {
                (old.id, old.generation, old.revision)
                    == (
                        choice.stamp.id,
                        choice.stamp.generation,
                        choice.stamp.revision,
                    )
            })
            && choice.captured.capture.expected.state() == b::State::Ineligible
            && !choice.captured.capture.session.physical_finished();
        if same {
            self.queues.active = Some(choice.stamp);
            self.queue_start_job(self.action, Intent::Boundary);
            self.queues.boundary.purpose = Some(Purpose::Rebind);
            self.queues.boundary.choice_capture = Some(choice.captured);
            self.queues.boundary.selected = Some(choice.selected);
            self.queues.phase = Phase::BoundaryState;
        } else if let Some(original) = self.successor_projection.as_ref() {
            match self
                .playback
                .as_ref()
                .unwrap()
                .discard_authorized_successor(original.session)
            {
                Ok(admission) => self.queues.boundary.discard = Some(admission.ticket),
                Err(_) => {
                    // Nonadmission: retain the original resolved choice while
                    // its capture stays current. A committed B wins unchanged.
                    self.queues.boundary.choice = Some(choice);
                }
            }
        }
    }
    /// Actual processing issuer consumes this opaque original core admission;
    /// it may not manufacture cleanup from a source-generation label alone.
    pub(in crate::application) fn queue_boundary_cleanup_ticket(
        &self,
    ) -> Option<crate::playback::device::CandidateDiscardTicket> {
        self.queues.boundary.discard
    }
    /// Called only after the original processing issuer releases its retained
    /// read-only B context following actual provider binding release/retirement.
    pub(in crate::application) fn queue_boundary_finish_cleanup(
        &mut self,
        ticket: crate::playback::device::CandidateDiscardTicket,
    ) -> bool {
        use crate::playback::device::CandidateDiscardStatus as D;
        if self.queues.boundary.discard != Some(ticket) {
            return false;
        }
        let live = &self.playback;
        let retiring = &self.retiring;
        let Some(player) = live
            .as_ref()
            .filter(|p| !matches!(p.successor_discard_status(ticket), D::Stale))
            .or_else(|| {
                retiring
                    .as_ref()
                    .map(|r| &r.playback)
                    .filter(|p| !matches!(p.successor_discard_status(ticket), D::Stale))
            })
        else {
            return false;
        };
        let safe = match player.successor_discard_status(ticket) {
            D::Completed => true,
            D::TaskRetired(r) => {
                r.reusable && r.io_completed && r.output_owner_joined && r.output_stop_acknowledged
            }
            _ => false,
        };
        if !safe {
            return false;
        }
        if self
            .successor_projection
            .as_ref()
            .is_some_and(|p| p.session != ticket.source_session())
        {
            return false;
        }
        self.successor_projection = None;
        if !player.acknowledge_successor_discard(ticket) {
            return false;
        }
        self.queues.boundary.discard = None;
        self.queues.boundary.choice = None;
        self.queues.boundary.successor_stamp = None;
        self.queues.boundary.successor_origin = None;
        self.queues.boundary.rebind_wait = None;
        self.queues.successor = None;
        self.queues.successor_repeat_mode = None;
        self.successor = None;
        true
    }
    pub(super) fn queue_boundary_retired(&mut self) {
        self.queue_boundary_retire_registration();
        self.queues.boundary.successor_origin = None;
        self.queues.boundary.successor_stamp = None;
        self.queues.boundary.forced_drain_fallback = false;
        self.queues.boundary.rebind_wait = None;
    }
    fn queue_boundary_retire_registration(&mut self) {
        if let Some(registered) = self.queues.boundary.registered.take() {
            self.shared.retire_active_boundary(
                registered.frontend,
                registered.capture.generation,
                registered.capture.action,
                &registered.capture.session,
            );
            self.library
                .playback_authority()
                .retire_owned_boundary(&registered.capture.session, registered.sql.token);
        }
    }
    /// Root prepared-result hunk calls this only after its original epoch,
    /// action, source-query and result revision checks. Disabled returns bytes.
    pub(in crate::application) fn queue_boundary_prepared(
        &mut self,
        prepared: Prepared,
    ) -> Result<(), Prepared> {
        if !self.queues.boundary.enabled {
            return Err(prepared);
        }
        if prepared.result.is_ok()
            && self.playback.as_ref().is_some_and(|p| {
                p.terminal_boundary_receipt().is_some() || p.handoff_interruption().is_some()
            })
        {
            // This result never entered the native continuation lane. Resolve
            // the frozen latest policy through the original Queue after actual
            // safe retirement; never replay this pre-drain member by label.
            self.queues.boundary.forced_drain_fallback = self.queues.successor.is_some();
            self.successor = None;
            self.queues.successor = None;
            self.queues.successor_repeat_mode = None;
            return Ok(());
        }
        if self.queues.boundary.prepared.is_some()
            || self.queues.boundary.pending.is_some()
            || self.queues.boundary.activation.is_some()
        {
            self.fail("A duplicate unadmitted successor preparation was refused; the original boundary work remains owned.");
            if let Some(player) = self.playback.as_mut() {
                let _ = player.pause();
            }
            self.successor = None;
            return Ok(());
        }
        self.queues.boundary.prepared = Some(prepared);
        self.successor = None;
        Ok(())
    }
    fn queue_boundary_publish_candidate(&mut self) {
        let Some(prepared) = self.queues.boundary.prepared.take() else {
            self.queue_boundary_abandon();
            return;
        };
        let Some(registered) = self.queues.boundary.registered.as_ref() else {
            self.queue_boundary_abandon();
            return;
        };
        let authorization = registered.capture.expected.authorization();
        let word = registered.capture.word;
        let revision = registered.sql.revision;
        match prepared.result {
            Ok((source, format, pin, _)) => {
                // A successful unadmitted candidate still owes fresh boundary
                // resolution if the old output ends before the serial transfer.
                self.queues.boundary.forced_drain_fallback = true;
                // Keep the pre-existing processing qualification: an already
                // required drain resolves latest policy AFTER safe terminal
                // retirement. A valid gapless candidate retains its path.
                if self.eq_successor_requires_drain() {
                    if let Some(player) = self.playback.as_ref() {
                        match player.queue_successor(None, 0, 0) {
                            Ok(_) => self.queues.boundary.forced_drain_fallback = true,
                            Err(error) => self.fail(&error.to_string()),
                        }
                    }
                    self.queues.successor = None;
                    self.queues.successor_repeat_mode = None;
                } else {
                    let result = self.playback.as_ref().unwrap().queue_authorized_successor(
                        &source,
                        revision,
                        self.view.query_generation,
                        authorization,
                        word,
                    );
                    match result {
                        Ok(Some(session)) => {
                            self.queues.boundary.forced_drain_fallback = false;
                            self.successor_projection = Some(SuccessorProjection {
                                action: registered.capture.action,
                                epoch: prepared.epoch,
                                session,
                                source,
                                format,
                                pin,
                            });
                            self.queues.boundary.successor_stamp = self.queues.active;
                            self.queues.boundary.successor_origin =
                                Some((session, revision, self.view.query_generation));
                            self.observe_successor_notification();
                        }
                        Ok(None) => (),
                        Err(error) => {
                            self.fail(&error.to_string());
                            self.queues.successor = None;
                        }
                    }
                }
            }
            Err(error) => {
                self.fail(error);
                if let Some(player) = self.playback.as_mut() {
                    let _ = player.pause();
                }
            }
        }
        self.queues.phase = Phase::Done;
    }
    fn queue_boundary_publish_rebind(&mut self) {
        let Some(registered) = self.queues.boundary.registered.as_ref() else {
            self.queue_boundary_abandon();
            return;
        };
        let Some(original) = self.successor_projection.as_ref() else {
            self.queue_boundary_abandon();
            return;
        };
        let Some((session, membership, query)) = self.queues.boundary.successor_origin else {
            self.queue_boundary_abandon();
            return;
        };
        if session != original.session {
            self.queue_boundary_abandon();
            return;
        }
        let result = self.playback.as_ref().unwrap().rebind_authorized_successor(
            &original.source,
            membership,
            query,
            registered.capture.expected.authorization(),
            registered.capture.word,
        );
        match result {
            Ok(_) => {
                self.queues.boundary.rebind_wait = Some((
                    original.session,
                    registered.capture.expected,
                    registered.capture.word,
                    registered.capture.identity,
                ));
                self.queues.successor_repeat_mode = Some(match registered.capture.word.mode() {
                    1 => settings::RepeatMode::Queue,
                    2 => settings::RepeatMode::One,
                    _ => settings::RepeatMode::Off,
                });
                self.queues.boundary.successor_stamp = self.queues.active;
            }
            Err(error) => self.fail(&error.to_string()),
        }
        self.queues.phase = Phase::Done;
    }
    pub(super) fn queue_boundary_forced_fallback(&self) -> bool {
        self.queues.boundary.forced_drain_fallback
    }
    pub(super) fn queue_boundary_unresolved_candidate(&self) -> bool {
        self.queues.boundary.prepared.is_some()
            || self.queues.boundary.pending.is_some()
            || self.queues.boundary.activation.is_some()
    }
    /// Whole-task retirement has its own original processing lifecycle ACK.
    /// It may supersede a selective ticket; it never manufactures the three
    /// selective progress facts or drops B while that output ACK is pending.
    fn queue_boundary_whole_retirement(&mut self) {
        use crate::playback::device::CandidateDiscardStatus as D;
        let ticket = self.queues.boundary.discard;
        let live = &self.playback;
        let retiring = &self.retiring;
        let Some(player) = live
            .as_ref()
            .filter(|p| ticket.is_none_or(|t| !matches!(p.successor_discard_status(t), D::Stale)))
            .or_else(|| {
                retiring.as_ref().map(|r| &r.playback).filter(|p| {
                    ticket.is_some_and(|t| !matches!(p.successor_discard_status(t), D::Stale))
                })
            })
        else {
            return;
        };
        if player.eq_lifecycle_pending() {
            return;
        }
        if let Some(ticket) = self.queues.boundary.discard {
            if let D::TaskRetired(retired) = player.successor_discard_status(ticket)
                && retired.reusable
                && retired.io_completed
                && retired.output_owner_joined
                && retired.output_stop_acknowledged
                && self.queue_boundary_finish_cleanup(ticket)
            {
                self.queue_restart_tick();
            }
            return;
        }
        if self.queues.job.is_some() || self.queues.waiting.is_some() {
            return;
        }
        let Some(receipt) = player.terminal_boundary_receipt() else {
            return;
        };
        if self.successor_projection.as_ref().is_some_and(|p| {
            p.session != receipt.identity.source_generation && p.epoch == self.epoch
        }) {
            // EOF on consumed A and this original joined/released receipt
            // exclude a positively submitted/consumed B. The root has ACKed
            // actual whole-output/compiler retirement above, not a scalar flag.
            self.successor_projection = None;
            self.successor = None;
            self.queues.successor = None;
            self.queues.successor_repeat_mode = None;
            self.queues.boundary.choice = None;
            self.queues.boundary.choice_capture = None;
            self.queues.boundary.successor_stamp = None;
            self.queues.boundary.successor_origin = None;
            self.queues.boundary.forced_drain_fallback = true;
            self.queue_restart_tick();
        }
    }
    fn queue_boundary_choice_resolved(
        &mut self,
        member: Option<CollectionMember>,
        stamp: CollectionStamp,
    ) {
        let Some(captured) = self.queues.boundary.choice_capture.take() else {
            self.queue_boundary_abandon();
            return;
        };
        if !self.queue_boundary_capture_current(&captured.capture) {
            self.queue_boundary_abandon();
            return;
        }
        let Some(selected) = self.queues.boundary.selected else {
            self.queue_boundary_abandon();
            return;
        };
        if member.is_none() {
            let key = ContinuationKey {
                action: captured.capture.action,
                generation: captured.capture.generation,
                source: captured.capture.identity.source_generation,
                member: captured.predecessor,
                stamp,
                policy: captured.capture.word,
            };
            if Some(stamp) == self.queues.active
                && stamp.library_revision == self.library.database_generation()
                && self.queue_continuation_allowed(key)
            {
                self.queues.boundary.continuation = Some(Continuation {
                    key,
                    decision: ContinuationDecision::NoNextKnown(ContinuationCapture {
                        key,
                        capture: captured.capture.clone(),
                    }),
                });
            }
        }
        self.queues.boundary.choice = Some(BoundaryChoice {
            member,
            stamp,
            captured,
            selected,
        });
        self.queues.boundary.purpose = None;
        self.queues.phase = Phase::Done;
    }
}
