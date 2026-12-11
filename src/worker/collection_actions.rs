//! Stage2b2a admitted track actions on the sole Stage2a draft owner.
//! Each Continue yields after one bounded store step; nothing runs automatically.
use super::*;
use crate::database::collection_selection::Scope;
use std::{error::Error, fmt, io};

/// Original failed admission owns these until the fatal worker closes/joins.
/// An unresolved discard must retain both pins rather than claiming retirement.
#[derive(Debug)]
pub(super) struct GroupAdmissionOwnership {
    pub(super) draft: Option<MembershipDraft>,
    pub(super) draft_pin: Option<GenerationPin>,
    pub(super) destination_pin: Option<GenerationPin>,
    pub(super) discard_resolved: bool,
}
#[derive(Debug)]
struct GroupAdmissionFailure {
    primary_step: &'static str,
    primary: LibraryError,
    // Discard, draft-pin release, destination-pin release: fixed finite stages.
    cleanup: [Option<(&'static str, LibraryError)>; 3],
}
impl fmt::Display for GroupAdmissionFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Group admission {} failed: {}",
            self.primary_step, self.primary
        )?;
        for (step, error) in self.cleanup.iter().flatten() {
            write!(f, "; cleanup {step} failed: {error}")?;
        }
        Ok(())
    }
}
impl Error for GroupAdmissionFailure {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        Some(&self.primary)
    }
}
#[cfg(test)]
pub(super) fn group_admission_test_causes(
    error: &LibraryError,
) -> Option<(
    &'static str,
    &LibraryError,
    [Option<(&'static str, &LibraryError)>; 3],
)> {
    let LibraryError::RuntimeCleanup {
        primary: Some(inner),
        ..
    } = error
    else {
        return None;
    };
    let LibraryError::Io(inner) = inner.as_ref() else {
        return None;
    };
    let diagnostic = inner.get_ref()?.downcast_ref::<GroupAdmissionFailure>()?;
    Some((
        diagnostic.primary_step,
        &diagnostic.primary,
        std::array::from_fn(|i| {
            diagnostic.cleanup[i]
                .as_ref()
                .map(|(step, error)| (*step, error))
        }),
    ))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Destination {
    Append(CollectionStamp),
    CreateQueue(CollectionName),
    CreatePlaylist(CollectionName),
    Temporary,
}
impl Destination {
    fn identity(&self) -> ActionDestination {
        match self {
            Self::Temporary => ActionDestination::Temporary,
            Self::Append(stamp) => ActionDestination::Append(*stamp),
            Self::CreateQueue(_) => ActionDestination::CreateQueue,
            Self::CreatePlaylist(_) => ActionDestination::CreatePlaylist,
        }
    }
    fn snapshot(&self) -> SnapshotDestination {
        match self {
            Self::Append(stamp) => SnapshotDestination::Replace(*stamp),
            Self::CreateQueue(name) => SnapshotDestination::CreateQueue(name.clone()),
            Self::CreatePlaylist(name) => SnapshotDestination::CreatePlaylist(name.clone()),
            Self::Temporary => SnapshotDestination::ReplaceTemporary,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionDestination {
    Temporary,
    Append(CollectionStamp),
    CreateQueue,
    CreatePlaylist,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActionToken(DraftToken, ActionDestination);
impl ActionToken {
    pub fn destination(self) -> ActionDestination {
        self.1
    }
    /// Pair this scalar with the resolved installation root before publication.
    /// RecoverOutcome must target that same installation before reclamation.
    pub fn receipt(self) -> MembershipDraft {
        self.0.receipt()
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Destination,
    Capture,
    Union,
    Shuffle,
    OrderedCapture,
    Seal,
    Prepared,
}
/// Immutable scalar handoff for source preparation and durable receipt capture.
/// The application owns retirement/cursor/state fences before PublishQueue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PreparedAction {
    pub token: ActionToken,
    pub first: Option<TrackId>,
    pub count: u64,
}
#[derive(Debug)]
pub enum Request {
    AdmitOrdered {
        capture: selection::CaptureToken,
        destination: Destination,
        order: TrackOrder,
    },
    Admit {
        capture: selection::CaptureToken,
        destination: Destination,
    },
    AdmitPlaylists {
        capture: playlists::CaptureToken,
        destination: Destination,
        order: playlists::PlaylistOrder,
    },
    AdmitGroups {
        capture: groups::CaptureToken,
        destination: Destination,
        order: TrackOrder,
    },
    Continue(ActionToken),
    Prepared(ActionToken),
    Publish(ActionToken),
    /// This is an explicit application authorization after its real audio and
    /// cursor fences. Preparation alone never authorizes temporary replacement.
    PublishQueue {
        token: ActionToken,
        expected: CollectionState,
        old: Option<QueueCursor>,
    },
    Outcome(ActionToken),
    Retire(ActionToken),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackOrder {
    Stored,
    Shuffle { seed: u64 },
}
impl Request {
    pub(super) fn cursor(&self) -> Option<&QueueCursor> {
        match self {
            Self::PublishQueue { old, .. } => old.as_ref(),
            _ => None,
        }
    }
}
#[derive(Debug)]
pub enum Response {
    Admitted(ActionToken),
    Progress { phase: Phase, inspected: usize },
    Prepared(PreparedAction),
    Published(CollectionStamp),
    Outcome(SnapshotOutcome),
}

pub(super) struct Action {
    token: ActionToken,
    scope: Option<Scope>,
    playlist_order: Option<playlists::PlaylistOrder>,
    group_capture: Option<crate::database::group_selection::GroupCapture>,
    track_order: TrackOrder,
    capture: i64,
    source_pin: Option<GenerationPin>,
    destination_pin: Option<GenerationPin>,
    destination: Destination,
    phase: Phase,
    after: Option<u64>,
    /// Once Publish was dispatched, Outcome must resolve its commit before
    /// another mutation. A lost/failed reply never permits a blind replay.
    uncertain: bool,
    published: bool,
}
impl State {
    fn unwind_group_admission(
        &mut self,
        db: &Database,
        primary_step: &'static str,
        primary: LibraryError,
        mut ownership: GroupAdmissionOwnership,
    ) -> LibraryError {
        let primary_uncertain = matches!(&primary, LibraryError::RuntimeCleanup { .. });
        let mut cleanup = [None, None, None];
        // An already uncertain transaction cannot safely run more SQL or drop
        // lifetime pins. Original worker fatal handling closes admission.
        if !primary_uncertain {
            ownership.discard_resolved = ownership.draft.is_none();
            if let Some(draft) = ownership.draft {
                match db.discard_membership_snapshot(draft) {
                    Ok(_) => ownership.discard_resolved = true,
                    Err(error) => cleanup[0] = Some(("draft discard", error)),
                }
            }
            if ownership.discard_resolved {
                if let Some(pin) = ownership.draft_pin {
                    match db.release_collection_generation(pin) {
                        Ok(()) => ownership.draft_pin = None,
                        Err(error) => cleanup[1] = Some(("draft pin release", error)),
                    }
                }
                // This independent release is attempted even if the prior one
                // failed; neither failure may overwrite the primary/other cause.
                if let Some(pin) = ownership.destination_pin {
                    match db.release_collection_generation(pin) {
                        Ok(()) => ownership.destination_pin = None,
                        Err(error) => cleanup[2] = Some(("destination pin release", error)),
                    }
                }
            }
        }
        if !primary_uncertain && cleanup.iter().all(Option::is_none) {
            return primary;
        }
        self.groups.admission_failure = Some(ownership);
        // Preserve LibraryError's existing fatal classification without changing
        // its public shape. The bounded diagnostic owns all original typed causes.
        LibraryError::RuntimeCleanup {
            primary: Some(Box::new(LibraryError::Io(io::Error::other(
                GroupAdmissionFailure {
                    primary_step,
                    primary,
                    cleanup,
                },
            )))),
            cleanup: None,
        }
    }
    fn action(&mut self, token: ActionToken, owner: u64) -> Result<&mut Action, LibraryError> {
        self.action
            .as_mut()
            .filter(|a| a.token == token && token.0.owner == owner)
            .ok_or_else(|| CollectionError::Stale.into())
    }
    pub(super) fn action_step(
        &mut self,
        db: &Database,
        owner: u64,
        request: Request,
    ) -> Result<Response, LibraryError> {
        let boundaries = self.boundaries.clone();
        if self.groups.admission_failure.is_some()
            && matches!(
                &request,
                Request::Admit { .. }
                    | Request::AdmitOrdered { .. }
                    | Request::AdmitPlaylists { .. }
                    | Request::AdmitGroups { .. }
            )
        {
            return Err(LibraryError::RuntimeCleanup {
                primary: None,
                cleanup: None,
            });
        }
        let (request, track_order) = match request {
            Request::AdmitOrdered {
                capture,
                destination,
                order,
            } => (
                Request::Admit {
                    capture,
                    destination,
                },
                order,
            ),
            request => (request, TrackOrder::Stored),
        };
        Ok(match request {
            Request::AdmitOrdered { .. } => unreachable!(),
            Request::Admit {
                capture,
                destination,
            } => {
                if self.draft.is_some() || self.action.is_some() {
                    return Err(CollectionError::Busy.into());
                }
                let scope = self.selection.action_input(db, capture, owner)?;
                // Obtain lifetime leases before changing ownership. Failures
                // leave the menu capture intact, including pin-cap rejection.
                let source_pin = scope
                    .collection()
                    .map(|s| db.pin_collection_generation(s))
                    .transpose()?;
                let destination_pin = if let Destination::Append(stamp) = &destination {
                    match db.pin_collection_generation(*stamp) {
                        Ok(pin) => Some(pin),
                        Err(error) => {
                            if let Some(pin) = source_pin {
                                db.release_collection_generation(pin)?;
                            }
                            return Err(error);
                        }
                    }
                } else {
                    None
                };
                let draft = match db.begin_membership_snapshot(destination.snapshot()) {
                    Ok(draft) => draft,
                    Err(error) => {
                        if let Some(pin) = destination_pin {
                            db.release_collection_generation(pin)?;
                        }
                        if let Some(pin) = source_pin {
                            db.release_collection_generation(pin)?;
                        }
                        return Err(error);
                    }
                };
                let draft_pin = match db.pin_membership_snapshot(draft) {
                    Ok(pin) => pin,
                    Err(error) => {
                        // No action has been admitted yet. If discard fails,
                        // stop this owner: reopen marks the unreachable draft
                        // abandoned instead of leaving a hidden builder running.
                        let cleanup = db.discard_membership_snapshot(draft);
                        if let Some(pin) = destination_pin {
                            db.release_collection_generation(pin)?;
                        }
                        if let Some(pin) = source_pin {
                            db.release_collection_generation(pin)?;
                        }
                        cleanup.map_err(|error| LibraryError::RuntimeCleanup {
                            primary: Some(Box::new(error)),
                            cleanup: None,
                        })?;
                        return Err(error);
                    }
                };
                let token = ActionToken(DraftToken { owner, draft }, destination.identity());
                self.draft = Some((token.0, draft_pin));
                let capture = self.selection.transfer_capture(capture);
                let phase = if matches!(destination, Destination::Append(_)) {
                    Phase::Destination
                } else {
                    if matches!(track_order, TrackOrder::Shuffle { .. }) {
                        Phase::Shuffle
                    } else {
                        Phase::Capture
                    }
                };
                self.action = Some(Action {
                    token,
                    scope: Some(scope),
                    playlist_order: None,
                    group_capture: None,
                    track_order,
                    capture,
                    source_pin,
                    destination_pin,
                    destination,
                    phase,
                    after: None,
                    uncertain: false,
                    published: false,
                });
                Response::Admitted(token)
            }
            Request::AdmitPlaylists {
                capture,
                destination,
                order,
            } => {
                if self.draft.is_some() || self.action.is_some() {
                    return Err(CollectionError::Busy.into());
                }
                let id = self.playlists.input(db, capture, owner)?;
                let destination_pin = if let Destination::Append(stamp) = &destination {
                    Some(db.pin_collection_generation(*stamp)?)
                } else {
                    None
                };
                let draft = match db.begin_membership_snapshot(destination.snapshot()) {
                    Ok(d) => d,
                    Err(e) => {
                        if let Some(p) = destination_pin {
                            db.release_collection_generation(p)?;
                        }
                        return Err(e);
                    }
                };
                let draft_pin = match db.pin_membership_snapshot(draft) {
                    Ok(p) => p,
                    Err(e) => {
                        let cleanup = db.discard_membership_snapshot(draft);
                        if let Some(p) = destination_pin {
                            db.release_collection_generation(p)?;
                        }
                        cleanup.map_err(|e| LibraryError::RuntimeCleanup {
                            primary: Some(Box::new(e)),
                            cleanup: None,
                        })?;
                        return Err(e);
                    }
                };
                let seed = match order {
                    playlists::PlaylistOrder::Stored => 0,
                    playlists::PlaylistOrder::Shuffle { seed } => seed,
                };
                if let Err(e) = db.playlist_admit(id, seed) {
                    let cleanup = db.discard_membership_snapshot(draft);
                    db.release_collection_generation(draft_pin)?;
                    if let Some(p) = destination_pin {
                        db.release_collection_generation(p)?;
                    }
                    cleanup.map_err(|e| LibraryError::RuntimeCleanup {
                        primary: Some(Box::new(e)),
                        cleanup: None,
                    })?;
                    return Err(e);
                }
                let token = ActionToken(DraftToken { owner, draft }, destination.identity());
                self.draft = Some((token.0, draft_pin));
                self.playlists.transfer(capture);
                let phase = if matches!(destination, Destination::Append(_)) {
                    Phase::Destination
                } else {
                    Phase::Union
                };
                self.action = Some(Action {
                    token,
                    scope: None,
                    playlist_order: Some(order),
                    group_capture: None,
                    track_order: TrackOrder::Stored,
                    capture: id,
                    source_pin: None,
                    destination_pin,
                    destination,
                    phase,
                    after: None,
                    uncertain: false,
                    published: false,
                });
                Response::Admitted(token)
            }
            Request::AdmitGroups {
                capture,
                destination,
                order,
            } => {
                if self.draft.is_some() || self.action.is_some() {
                    return Err(CollectionError::Busy.into());
                }
                let group = self.groups.input(db, capture, owner)?;
                let id = group.id;
                let destination_pin = if let Destination::Append(stamp) = &destination {
                    Some(db.pin_collection_generation(*stamp)?)
                } else {
                    None
                };
                let draft = match db.begin_membership_snapshot(destination.snapshot()) {
                    Ok(d) => d,
                    Err(primary) => {
                        return Err(self.unwind_group_admission(
                            db,
                            "draft begin",
                            primary,
                            GroupAdmissionOwnership {
                                draft: None,
                                draft_pin: None,
                                destination_pin,
                                discard_resolved: false,
                            },
                        ));
                    }
                };
                let draft_pin = match db.pin_membership_snapshot(draft) {
                    Ok(p) => p,
                    Err(primary) => {
                        return Err(self.unwind_group_admission(
                            db,
                            "draft pin",
                            primary,
                            GroupAdmissionOwnership {
                                draft: Some(draft),
                                draft_pin: None,
                                destination_pin,
                                discard_resolved: false,
                            },
                        ));
                    }
                };
                let seed = match order {
                    TrackOrder::Stored => 0,
                    TrackOrder::Shuffle { seed } => seed,
                };
                if let Err(primary) = db.group_admit(&group, seed) {
                    return Err(self.unwind_group_admission(
                        db,
                        "capture admission",
                        primary,
                        GroupAdmissionOwnership {
                            draft: Some(draft),
                            draft_pin: Some(draft_pin),
                            destination_pin,
                            discard_resolved: false,
                        },
                    ));
                }
                let token = ActionToken(DraftToken { owner, draft }, destination.identity());
                self.draft = Some((token.0, draft_pin));
                self.groups.transfer(capture);
                let phase = if matches!(destination, Destination::Append(_)) {
                    Phase::Destination
                } else {
                    Phase::Union
                };
                self.action = Some(Action {
                    token,
                    scope: None,
                    playlist_order: Some(match order {
                        TrackOrder::Stored => playlists::PlaylistOrder::Stored,
                        TrackOrder::Shuffle { seed } => playlists::PlaylistOrder::Shuffle { seed },
                    }),
                    group_capture: Some(group),
                    track_order: TrackOrder::Stored,
                    capture: id,
                    source_pin: None,
                    destination_pin,
                    destination,
                    phase,
                    after: None,
                    uncertain: false,
                    published: false,
                });
                Response::Admitted(token)
            }
            Request::Continue(token) => {
                let action = self.action(token, owner)?;
                if action.uncertain || action.published {
                    return Err(CollectionError::Busy.into());
                }
                action.check_source(db)?;
                let inspected = match action.phase {
                    Phase::Destination => {
                        let Destination::Append(stamp) = action.destination else {
                            unreachable!()
                        };
                        let page = db.membership_page(stamp, action.after)?;
                        let tracks: Vec<_> = page.rows.iter().map(|r| r.track).collect();
                        db.stage_membership_chunk(token.0.draft, &tracks)?;
                        action.after = page.next_after;
                        if action.after.is_none() {
                            action.phase = if action.playlist_order.is_some() {
                                Phase::Union
                            } else {
                                if matches!(action.track_order, TrackOrder::Shuffle { .. }) {
                                    Phase::Shuffle
                                } else {
                                    Phase::Capture
                                }
                            };
                        }
                        page.inspected
                    }
                    Phase::Capture => {
                        let (next, inspected) = db.stage_action_capture(
                            token.0.draft,
                            action.scope.as_ref().unwrap(),
                            action.capture,
                            action.after,
                        )?;
                        action.after = next;
                        if next.is_none() {
                            action.phase = Phase::Seal;
                        }
                        inspected
                    }
                    Phase::Union => {
                        let (inspected, complete) = if let Some(group) = &mut action.group_capture {
                            db.group_union_step(group)?
                        } else {
                            db.playlist_union_step(action.capture)?
                        };
                        if complete {
                            action.phase = if matches!(
                                action.playlist_order,
                                Some(playlists::PlaylistOrder::Shuffle { .. })
                            ) {
                                Phase::Shuffle
                            } else {
                                Phase::OrderedCapture
                            };
                        }
                        inspected
                    }
                    Phase::Shuffle => {
                        let (inspected, complete) = if let Some(group) = &mut action.group_capture {
                            db.group_shuffle_step(group)?
                        } else if let Some(scope) = &action.scope {
                            let TrackOrder::Shuffle { seed } = action.track_order else {
                                unreachable!()
                            };
                            let (next, inspected) = db.shuffle_action_capture_step(
                                scope,
                                action.capture,
                                action.after,
                                seed,
                            )?;
                            action.after = next;
                            (inspected, next.is_none())
                        } else {
                            db.playlist_shuffle_step(action.capture)?
                        };
                        if complete {
                            action.phase = Phase::OrderedCapture;
                        }
                        inspected
                    }
                    Phase::OrderedCapture => {
                        let (inspected, complete) = if let Some(group) = &mut action.group_capture {
                            db.group_feed_step(
                                group,
                                token.0.draft,
                                matches!(
                                    action.playlist_order,
                                    Some(playlists::PlaylistOrder::Shuffle { .. })
                                ),
                            )?
                        } else if let Some(scope) = &action.scope {
                            db.feed_shuffled_action_capture(scope, action.capture, token.0.draft)?
                        } else {
                            db.playlist_feed_step(
                                action.capture,
                                token.0.draft,
                                matches!(
                                    action.playlist_order,
                                    Some(playlists::PlaylistOrder::Shuffle { .. })
                                ),
                            )?
                        };
                        if complete {
                            action.phase = Phase::Seal;
                        }
                        inspected
                    }
                    Phase::Seal => {
                        db.seal_membership_snapshot(token.0.draft)?;
                        action.phase = Phase::Prepared;
                        0
                    }
                    Phase::Prepared => 0,
                };
                Response::Progress {
                    phase: action.phase,
                    inspected,
                }
            }
            Request::Prepared(token) => {
                let action = self.action(token, owner)?;
                action.before_publish(db)?;
                let (first, count) = db.prepared_action_head(token.0.draft)?;
                Response::Prepared(PreparedAction {
                    token,
                    first,
                    count,
                })
            }
            Request::Publish(token) => {
                let action = self.action(token, owner)?;
                if action.destination == Destination::Temporary {
                    return Err(CollectionError::TemporaryImmutable.into());
                }
                action.before_publish(db)?;
                if let (Some(b), Destination::Append(stamp)) = (&boundaries, &action.destination) {
                    b.collection(stamp.id)?;
                }
                // Set before dispatch; any error must be resolved by indexed
                // readback. Success is the committed result even if cancelled.
                action.uncertain = true;
                let stamp = db.publish_membership_snapshot(token.0.draft)?;
                action.uncertain = false;
                action.published = true;
                Response::Published(stamp)
            }
            Request::PublishQueue {
                token,
                expected,
                old,
            } => {
                let action = self.action(token, owner)?;
                if !matches!(action.destination, Destination::Temporary)
                    && !matches!(action.destination, Destination::Append(stamp)
                        if Some(stamp.id) == expected.selected_queue.map(CollectionId::Queue))
                {
                    return Err(CollectionError::Stale.into());
                }
                action.before_publish(db)?;
                if let Some(b) = &boundaries {
                    b.selection()?;
                }
                action.uncertain = true;
                let stamp = db.publish_queue_snapshot(token.0.draft, expected, old.as_ref())?;
                action.uncertain = false;
                action.published = true;
                Response::Published(stamp)
            }
            Request::Outcome(token) => {
                let action = self.action(token, owner)?;
                let outcome = db.membership_snapshot_outcome(token.0.draft)?;
                action.observe(outcome);
                Response::Outcome(outcome)
            }
            Request::Retire(token) => {
                // Readback/discard must succeed before any ownership is released.
                // A committed result wins and discard never undoes publication.
                let action = self.action(token, owner)?;
                let outcome = db.discard_membership_snapshot(token.0.draft)?;
                let group_owned = action.group_capture.is_some();
                if group_owned {
                    db.group_retire_set(action.capture)?;
                } else if action.playlist_order.is_some() {
                    db.playlist_retire(action.capture)?;
                } else {
                    db.retire_selection_set(action.capture)?;
                }
                if let Some(pin) = action.source_pin.take() {
                    db.release_collection_generation(pin)?;
                }
                if let Some(pin) = action.destination_pin.take() {
                    db.release_collection_generation(pin)?;
                }
                db.release_collection_generation(self.draft.as_ref().unwrap().1)?;
                self.draft = None;
                self.action = None;
                if group_owned {
                    self.groups.action_retired();
                }
                Response::Outcome(outcome)
            }
        })
    }
}
impl Action {
    fn check_source(&self, db: &Database) -> Result<(), LibraryError> {
        if let Some(group) = &self.group_capture {
            db.group_check_action(group)
        } else if let Some(scope) = &self.scope {
            db.check_action_source(scope, self.capture)
        } else {
            db.playlist_check_source(self.capture)
        }
    }

    fn before_publish(&self, db: &Database) -> Result<(), LibraryError> {
        if self.phase != Phase::Prepared || self.uncertain || self.published {
            return Err(CollectionError::Busy.into());
        }
        self.check_source(db)
    }
    fn observe(&mut self, outcome: SnapshotOutcome) {
        self.uncertain = false;
        self.published = matches!(
            outcome,
            SnapshotOutcome::Published(_)
                | SnapshotOutcome::Retired(_)
                | SnapshotOutcome::NotRetained
        );
    }
}

#[cfg(test)]
#[path = "../../dev/tests/collection_actions.rs"]
mod tests;
