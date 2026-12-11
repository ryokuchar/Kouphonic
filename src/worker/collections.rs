//! Stage2a transport/store protocol. UI checked-selection captures and bulk
//! ordering are a separate layer; a TrackBatch is never a UI selection token.
use super::*;
#[cfg(feature = "row-input-diagnostics")]
use crate::collections::navigation_timing as nt;
use crate::collections::*;
#[path = "collection_actions.rs"]
pub mod actions;
#[path = "group_selection.rs"]
pub mod groups;
#[path = "playlist_actions.rs"]
pub mod playlists;
#[path = "collection_selection.rs"]
pub mod selection;
#[path = "collection_views.rs"]
pub mod views;

// Catalog SQL materializes one lookahead row before popping its continuation.
const PAYLOAD_ROWS: usize = MAX_COLLECTION_PAGE + 1;

/// The unique reply keeps either real display storage or a SQL-only charge.
/// Both retain the original shared reservation until the reply is released.
#[derive(Debug)]
enum Payload {
    Rows(PageBuilder),
    External(crate::page::ExternalReservation),
}
impl Payload {
    fn rows(self) -> PageBuilder {
        match self {
            Self::Rows(rows) => rows,
            Self::External(_) => unreachable!("Display-row request requires row storage"),
        }
    }
    fn charge_external(&mut self, strings: usize, rows: usize) -> Result<(), PageError> {
        match self {
            Self::Rows(page) => page.charge_external(strings, rows),
            Self::External(reservation) => reservation.charge_external(strings, rows),
        }
    }
}

/// Fixed-capacity input, checked before copying. No caller-sized Vec crosses
/// the worker boundary. Deduplication/order are owned by the store generation.
#[derive(Debug)]
pub struct TrackBatch {
    tracks: [Option<TrackId>; MAX_MEMBERSHIP_BATCH],
    len: usize,
}
impl TrackBatch {
    pub fn new(tracks: &[TrackId]) -> Result<Self, CollectionError> {
        if tracks.len() > MAX_MEMBERSHIP_BATCH {
            return Err(CollectionError::BatchTooLarge);
        }
        let mut batch = Self {
            tracks: [None; MAX_MEMBERSHIP_BATCH],
            len: tracks.len(),
        };
        for (slot, track) in batch.tracks.iter_mut().zip(tracks) {
            *slot = Some(*track);
        }
        Ok(batch)
    }
}

/// Opaque receipt scoped to one worker lifetime. Retained by the SQL owner
/// through outcome readback; RetireDraft releases it and permits another begin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DraftToken {
    owner: u64,
    draft: MembershipDraft,
}
impl DraftToken {
    /// Read-only recovery receipt. The caller must retain the installation
    /// association and read it back before requesting reclamation after reopen.
    pub fn receipt(self) -> MembershipDraft {
        self.draft
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PinToken {
    owner: u64,
    pin: GenerationPin,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScanToken {
    owner: u64,
    scan: MembershipScan,
    rank_track: Option<TrackId>,
}
impl ScanToken {
    pub fn stamp(self) -> CollectionStamp {
        self.scan.stamp
    }
    /// Exact requested anchor, not a saved cursor or prepared playback target.
    /// Compare with the acknowledged consumed current TrackId before publication.
    pub fn rank_track(self) -> Option<TrackId> {
        self.rank_track
    }
}

/// One bounded store step per request. In particular, Prepare never seals or
/// publishes, and Reclaim never loops to completion. Each step retires its SQL
/// statements before reserved playback proof/capture work is checked again.
#[derive(Debug)]
// The single mailbox owns this fixed inline batch; boxing adds an allocation
// without lowering its admitted live ownership.
#[allow(clippy::large_enum_variant)]
pub enum Request {
    Action(actions::Request),
    PlaylistsSelection(playlists::Request),
    GroupsSelection(groups::Request),
    Selection(selection::Request),
    FieldGroups {
        field: crate::library_fields::FieldId,
        registry: crate::library_fields::projection::RegistryStamp,
        after: Option<crate::query::GroupId>,
    },
    ValueGroup { track:TrackId, field:crate::library_fields::FieldId, ordinal:u32, database:u64 },
    State,
    Queues,
    Playlists {
        after: Option<PlaylistId>,
    },
    PlaylistCount,
    Summary(CollectionId),
    Members {
        stamp: CollectionStamp,
        after: Option<u64>,
    },
    /// Independent stored-order metadata; does not open/replace a table scope.
    /// Returns Response::Members with Some(rich_rows), even for an empty page.
    RichMembers {
        stamp: CollectionStamp,
        after: Option<u64>,
    },
    Neighbor {
        stamp: CollectionStamp,
        after: Option<u64>,
        direction: Navigation,
    },
    Ordinal {
        stamp: CollectionStamp,
        track: TrackId,
    },
    Count(CollectionStamp),
    BeginCount(CollectionStamp),
    BeginRank {
        stamp: CollectionStamp,
        track: TrackId,
    },
    Scan(ScanToken),
    CreateQueue(CollectionName),
    CreatePlaylist(CollectionName),
    Rename {
        stamp: CollectionStamp,
        name: CollectionName,
    },
    AppendOne {
        stamp: CollectionStamp,
        track: TrackId,
    },
    RemoveOne {
        stamp: CollectionStamp,
        track: TrackId,
    },
    Pin(CollectionStamp),
    Release(PinToken),
    Begin(SnapshotDestination),
    Prepare {
        token: DraftToken,
        tracks: TrackBatch,
    },
    Seal(DraftToken),
    Publish(DraftToken),
    /// The application must supply the final acknowledged consumed cursor and
    /// session stamp. This request grants no audio retirement/admission fence.
    PublishQueue {
        token: DraftToken,
        expected: CollectionState,
        old: Option<QueueCursor>,
    },
    Outcome(DraftToken),
    /// Indexed readback after reopening the same installation. Does not resume,
    /// replay or publish an old request; NotRetained is never replay permission.
    RecoverOutcome(MembershipDraft),
    /// Cancellation is explicit owner retirement, not a blind mutation retry.
    /// A published outcome wins even when the caller intended cancellation.
    RetireDraft(DraftToken),
    Cursor(CollectionStamp),
    Checkpoint {
        stamp: CollectionStamp,
        cursor: Option<QueueCursor>,
    },
    Select {
        expected: CollectionState,
        target: CollectionStamp,
        old: Option<QueueCursor>,
    },
    RecordPlaying(CollectionStamp),
    Delete {
        stamp: CollectionStamp,
        expected: CollectionState,
    },
    Reclaim,
    ReclaimStale {
        after: Option<(TrackId, MembershipGeneration)>,
    },
    ReclaimTombstones {
        after: Option<TrackId>,
    },
}
impl Request {
    fn has_payload(&self) -> bool {
        if let Self::Selection(request) = self {
            return request.has_payload();
        }
        matches!(
            self,
            Self::GroupsSelection(groups::Request::BindPage { .. })
                | Self::FieldGroups { .. }
                | Self::Queues
                | Self::Playlists { .. }
                | Self::Summary(_)
                | Self::Members { .. }
                | Self::RichMembers { .. }
        )
    }
    fn validate(&self) -> Result<(), Admission> {
        let cursor = match self {
            Self::Action(request) => request.cursor(),
            Self::PublishQueue { old, .. } | Self::Select { old, .. } => old.as_ref(),
            Self::Checkpoint { cursor, .. } => cursor.as_ref(),
            _ => None,
        };
        if cursor.is_some_and(|c| {
            c.validate().is_err()
                || c.object_key.capacity() > 32_768
                || c.stream_fingerprint.capacity() > 2048
        }) {
            return Err(Admission::InvalidOffset);
        }
        Ok(())
    }
}

#[derive(Debug)]
pub enum Response {
    Action(actions::Response),
    PlaylistsSelection(playlists::Response),
    GroupsSelection(groups::Response),
    Selection(selection::Response),
    Groups(views::Groups),
    Done,
    State(CollectionState),
    Queues(views::Summaries),
    Playlists(views::Catalog),
    Number(u64),
    Summary(views::Summary),
    Members(views::Members),
    Neighbor(NeighborStep),
    OptionalNumber(Option<u64>),
    Scan(Option<ScanToken>),
    ScanProgress {
        token: ScanToken,
        progress: ScanProgress,
    },
    Stamp(CollectionStamp),
    Pin(PinToken),
    Draft(DraftToken),
    Outcome(SnapshotOutcome),
    Cursor(Option<QueueCursor>),
    Selected(Option<QueueId>),
    Reclaimed(CollectionCleanup),
    StaleReclaimed(StaleCleanup),
    TombstonesReclaimed(TombstoneCleanup),
}

/// Unique result owner. Borrow the response, copy scalar receipts, then drop
/// before admitting another collection request. Payload reservations remain
/// charged until this owner is dropped, including after polling.
pub struct Reply {
    request_id: u64,
    result: Result<Response, LibraryError>,
    _payload: Option<Payload>,
    _reservation: Reservation,
}
impl Reply {
    pub fn request_id(&self) -> u64 {
        self.request_id
    }
    pub fn result(&self) -> Result<&Response, &LibraryError> {
        self.result.as_ref()
    }
    /// Move the packed page out of its original reply. The page retains its
    /// shared budget charge; consuming the reply releases only the mailbox.
    /// Other response kinds retain their original owner unchanged.
    pub fn into_field_page(self) -> Result<Arc<crate::page::FieldPage>, Self> {
        if !matches!(&self.result, Ok(Response::Selection(selection::Response::Fields(_)))) {
            return Err(self);
        }
        let Ok(Response::Selection(selection::Response::Fields(page))) = self.result else {
            unreachable!("Packed field response checked above")
        };
        Ok(page.0)
    }
    pub(super) fn checked_cleanup(self) -> Result<Self, LibraryError> {
        if matches!(&self.result, Err(LibraryError::RuntimeCleanup { .. })) {
            return Err(self.result.err().unwrap());
        }
        Ok(self)
    }
}

/// Cancels only work which has not started. A completed transaction/result wins.
/// To cancel a prepared generation, follow with RetireDraft and inspect outcome.
#[derive(Clone, Default)]
pub struct Cancellation(Arc<AtomicBool>);
impl Cancellation {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }
}

struct Reservation(Arc<AtomicBool>);
impl Drop for Reservation {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}
pub(super) struct Work {
    request_id: u64,
    request: Request,
    cancel: Cancellation,
    payload: Option<Payload>,
    field_payload: Option<crate::page::FieldPageBuilder>,
    reservation: Reservation,
}
#[derive(Default)]
pub(super) struct Mailbox {
    reserved: Arc<AtomicBool>,
    state: Mutex<(Option<Work>, Option<Reply>)>,
    #[cfg(test)]
    pub(super) step_gate: Arc<crate::playback::device::DeviceTestGate>,
    #[cfg(test)]
    pub(super) ordinary_at_step: AtomicU64,
}
impl Mailbox {
    pub(super) fn take(&self) -> Option<Work> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .0
            .take()
    }
    fn poll(&self) -> Option<Reply> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .1
            .take()
    }
    pub(super) fn finish(&self, reply: Reply) {
        let mut state=self.state.lock().unwrap_or_else(|e| e.into_inner());
        #[cfg(feature = "row-input-diagnostics")]
        let request=reply.request_id();
        state.1 = Some(reply);
        #[cfg(feature = "row-input-diagnostics")]
        nt::record(nt::Kind::MailboxReady,request,[0;4]);
    }
    pub(super) fn close(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(work) = state.0.take() {
            state.1 = Some(Reply {
                request_id: work.request_id,
                result: Err(LibraryError::Closed),
                _payload: work.payload,
                _reservation: work.reservation,
            });
        }
    }
}
impl LibraryWorker {
    // The Application owner is the sole collection submitter. A polled
    // dynamic reply still owns this slot until the UI consumes it.
    pub(crate) fn collection_slot_available(&self) -> bool {
        !self.control.collections.reserved.load(Ordering::Acquire)
    }

    /// Enqueue/poll performs no SQL or channel wait. One request/in-flight/result
    /// owner total, independent of ordinary UI result backpressure. Rich catalog
    /// and member results share the existing four page reservations.
    pub fn try_collection(
        &self,
        request_id: u64,
        request: Request,
        cancel: Cancellation,
    ) -> Result<(), Admission> {
        if self.control.stopping() {
            return Err(Admission::Closed);
        }
        request.validate()?;
        let mailbox = &self.control.collections;
        mailbox
            .reserved
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| Admission::QueueFull)?;
        let reservation = Reservation(mailbox.reserved.clone());
        let field_payload = if let Request::Selection(selection::Request::FieldPage {
            projection,
            ..
        }) = &request
        {
            let admitted = self
                .control
                .fields_admitted
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let registry = admitted.as_ref().ok_or(Admission::StaleQuery)?;
            if projection.registry.incarnation == 0
                || projection.registry.presentation_revision != registry.presentation_revision
                || projection.registry.extraction_revision != registry.extraction_revision
            {
                return Err(Admission::StaleQuery);
            }
            let columns = crate::page::FieldColumns::from_registry(registry)
                .map_err(|_| Admission::AllocationFailed)?;
            Some(
                self.budget
                    .reserve_fields(columns)
                    .map_err(|_| Admission::PageBudgetExhausted)?,
            )
        } else {
            None
        };
        let payload = if request.has_payload() {
            let mut page = if matches!(
                &request,
                Request::Queues | Request::Playlists { .. } | Request::Summary(_) | Request::Members { .. }
            ) {
                self.budget.reserve_external().map(Payload::External)
            } else {
                self.budget.reserve().map(Payload::Rows)
            }
            .map_err(|_| Admission::PageBudgetExhausted)?;
            // Reserve the maximum external catalog/name/member allocation before
            // SQL. Rich requests additionally admit their real DisplayRow buffer.
            let rich = matches!(
                &request,
                Request::FieldGroups { .. }
                    | Request::Selection(selection::Request::RichPage { .. })
                    | Request::RichMembers { .. }
            );
            page.charge_external(
                if rich {
                    0
                } else {
                    PAYLOAD_ROWS * MAX_NAME_BYTES
                },
                if rich {
                    if matches!(&request, Request::FieldGroups { .. }) {
                        0
                    } else if matches!(&request, Request::RichMembers { .. }) {
                        MAX_COLLECTION_PAGE * std::mem::size_of::<CollectionMember>()
                    } else {
                        MAX_COLLECTION_PAGE * std::mem::size_of::<(u64, bool)>()
                    }
                } else {
                    PAYLOAD_ROWS * std::mem::size_of::<CollectionSummary>()
                },
            )
            .map_err(|_| Admission::AllocationFailed)?;
            Some(page)
        } else {
            None
        };
        {
            let mut state = mailbox.state.lock().unwrap_or_else(|e| e.into_inner());
            if self.control.stopping() {
                return Err(Admission::Closed);
            }
            state.0 = Some(Work {
                request_id,
                request,
                cancel,
                payload,
                field_payload,
                reservation,
            });
        }
        self.control.notify();
        Ok(())
    }
    pub fn poll_collection(&self) -> Option<Reply> {
        self.control.collections.poll()
    }
}

#[derive(Default)]
pub(super) struct State {
    pub(super) boundaries: Option<Arc<super::playback_authority::BoundaryRegistry>>,
    draft: Option<(DraftToken, GenerationPin)>,
    draft_destination: Option<CollectionId>,
    action: Option<actions::Action>,
    pub(super) selection: selection::State,
    playlists: playlists::State,
    groups: groups::State,
}
impl State {
    fn draft(&self, token: DraftToken, owner: u64) -> Result<MembershipDraft, LibraryError> {
        if self.action.is_some()
            || token.owner != owner
            || self.draft.as_ref().map(|v| v.0) != Some(token)
        {
            return Err(CollectionError::Stale.into());
        }
        Ok(token.draft)
    }
    pub(super) fn execute(&mut self, db: &Database, owner: u64, mut work: Work) -> Reply {
        #[cfg(feature = "row-input-diagnostics")]
        let diagnostic_kind=nt::request_kind(&work.request);
        #[cfg(feature = "row-input-diagnostics")]
        nt::record(nt::Kind::WorkerStart,work.request_id,[diagnostic_kind,0,0,0]);
        // An admitted action's terminal readback/retirement is itself the
        // cancellation fence. A cancelled request cannot suppress the committed
        // outcome or strand its pins; primitive request semantics stay intact.
        let terminal_action = matches!(
            &work.request,
            Request::Action(actions::Request::Outcome(_) | actions::Request::Retire(_))
        ) || matches!(&work.request,Request::PlaylistsSelection(r) if r.terminal())
            || matches!(&work.request,Request::GroupsSelection(r) if r.terminal())
            || matches!(
                &work.request,
                Request::Selection(
                    selection::Request::AllSummary { .. }
                        | selection::Request::CancelAll { .. }
                        | selection::Request::RetireAll { .. }
                        | selection::Request::RetireScope(_)
                        | selection::Request::RetireCapture(_)
                )
            );
        let result = if work.cancel.0.load(Ordering::Acquire) && !terminal_action {
            Err(LibraryError::CollectionCancelled)
        } else if let Request::Selection(selection::Request::RichPage { token, start }) =
            &work.request
        {
            self.selection
                .rich_page(
                    db,
                    owner,
                    *token,
                    *start,
                    work.payload.take().expect("Rich-page admission").rows(),
                )
                .map(Response::Selection)
        } else if let Request::Selection(selection::Request::FieldPage {
            token,
            projection,
            start,
        }) = &work.request
        {
            self.selection
                .field_page(
                    db,
                    owner,
                    *token,
                    *projection,
                    *start,
                    work.field_payload.take().expect("Field-page admission"),
                )
                .map(Response::Selection)
        } else if let Request::FieldGroups {
            field,
            registry,
            after,
        } = &work.request
        {
            db.group_population_pending().and_then(|pending| {
                if pending {
                    Err(CollectionError::Busy.into())
                } else {
                    db.field_group_page(
                        *field,
                        *registry,
                        *after,
                        work.payload.take().expect("Group-page admission").rows(),
                    )
                    .and_then(|page| {
                        let receipt = self.groups.catalog_page(db, owner, &page)?;
                        Ok(Response::Groups(views::Groups(page, receipt)))
                    })
                }
            })
        } else if let Request::RichMembers { stamp, after } = &work.request {
            db.rich_members_page(
                *stamp,
                *after,
                work.payload.take().expect("Rich-members admission").rows(),
            )
            .map(Response::Members)
        } else {
            self.step(db, owner, work.request)
        };
        #[cfg(feature = "row-input-diagnostics")]
        {
            let (rows,inspected)=match &result {
                Ok(Response::Selection(selection::Response::Progress(p)))=>(p.rows,p.inspected as u64),
                Ok(Response::Selection(selection::Response::Fields(p)))=>(p.view().rows().len() as u64,p.view().inspected() as u64),
                _=>(0,0),
            };
            nt::record(nt::Kind::WorkerEnd,work.request_id,[diagnostic_kind,u64::from(result.is_err()),rows,inspected]);
        }
        Reply {
            request_id: work.request_id,
            result,
            _payload: work.payload,
            _reservation: work.reservation,
        }
    }
    fn step(
        &mut self,
        db: &Database,
        owner: u64,
        request: Request,
    ) -> Result<Response, LibraryError> {
        Ok(match request {
            Request::Action(request) => Response::Action(self.action_step(db, owner, request)?),
            Request::PlaylistsSelection(request) => {
                Response::PlaylistsSelection(self.playlists.step(db, owner, request)?)
            }
            Request::GroupsSelection(request) => {
                Response::GroupsSelection(self.groups.step(db, owner, request)?)
            }
            Request::Selection(request) => {
                Response::Selection(self.selection.step(db, owner, request)?)
            }
            Request::FieldGroups { .. } => unreachable!("Groups require the admitted builder"),
            Request::ValueGroup{track,field,ordinal,database} => Response::OptionalNumber(db.selected_value_group(track,field,ordinal,database)?.map(|g|g.get() as u64)),
            Request::State => Response::State(db.collection_state()?),
            Request::Queues => Response::Queues(views::Summaries(db.queue_catalog()?)),
            Request::Playlists { after } => {
                Response::Playlists(views::Catalog(db.playlist_catalog(after)?))
            }
            Request::PlaylistCount => Response::Number(db.playlist_count()?),
            Request::Summary(id) => Response::Summary(views::Summary(db.collection_summary(id)?)),
            Request::Members { stamp, after } => {
                Response::Members(views::Members(db.membership_page(stamp, after)?, None))
            }
            Request::RichMembers { .. } => unreachable!("Rich-members admission owns builder"),
            Request::Neighbor {
                stamp,
                after,
                direction,
            } => Response::Neighbor(db.membership_neighbor_step(stamp, after, direction)?),
            Request::Ordinal { stamp, track } => {
                Response::OptionalNumber(db.membership_ordinal(stamp, track)?)
            }
            Request::Count(stamp) => Response::OptionalNumber(db.membership_count(stamp)?),
            Request::BeginCount(stamp) => Response::Scan(Some(ScanToken {
                owner,
                scan: db.begin_membership_count(stamp)?,
                rank_track: None,
            })),
            Request::BeginRank { stamp, track } => Response::Scan(
                db.begin_membership_rank(stamp, track)?
                    .map(|scan| ScanToken {
                        owner,
                        scan,
                        rank_track: Some(track),
                    }),
            ),
            Request::Scan(mut token) => {
                if token.owner != owner {
                    return Err(CollectionError::Stale.into());
                }
                if let Some(track) = token.rank_track
                    && db.membership_ordinal(token.stamp(), track)?.is_none()
                {
                    return Err(CollectionError::Stale.into());
                }
                let progress = db.step_membership_scan(&mut token.scan)?;
                Response::ScanProgress { token, progress }
            }
            Request::CreateQueue(name) => Response::Stamp(db.create_user_queue(name)?),
            Request::CreatePlaylist(name) => Response::Stamp(db.create_playlist(name)?),
            Request::Rename { stamp, name } => {
                db.rename_collection(stamp, name)?;
                Response::Done
            }
            Request::AppendOne { stamp, track } => {
                if db.membership_ordinal(stamp, track)?.is_none()
                    && let Some(b) = &self.boundaries
                {
                    b.collection(stamp.id)?;
                }
                Response::Stamp(db.append_member(stamp, track)?)
            }
            Request::RemoveOne { stamp, track } => {
                if db.membership_ordinal(stamp, track)?.is_some()
                    && let Some(b) = &self.boundaries
                {
                    b.collection(stamp.id)?;
                }
                Response::Stamp(db.remove_member(stamp, track)?)
            }
            Request::Pin(stamp) => Response::Pin(PinToken {
                owner,
                pin: db.pin_collection_generation(stamp)?,
            }),
            Request::Release(token) => {
                if token.owner != owner {
                    return Err(CollectionError::Stale.into());
                }
                db.release_collection_generation(token.pin)?;
                Response::Done
            }
            Request::Begin(destination) => {
                if self.draft.is_some() {
                    return Err(CollectionError::Busy.into());
                }
                let target = match &destination {
                    SnapshotDestination::Replace(stamp) => Some(stamp.id),
                    SnapshotDestination::ReplaceTemporary => db
                        .queue_catalog()?
                        .into_iter()
                        .find(|q| q.temporary)
                        .map(|q| q.stamp.id),
                    _ => None,
                };
                let draft = db.begin_membership_snapshot(destination)?;
                let pin = match db.pin_membership_snapshot(draft) {
                    Ok(pin) => pin,
                    Err(error) => {
                        db.discard_membership_snapshot(draft)?;
                        return Err(error);
                    }
                };
                let token = DraftToken { owner, draft };
                self.draft = Some((token, pin));
                self.draft_destination = target;
                Response::Draft(token)
            }
            Request::Prepare { token, tracks } => {
                let draft = self.draft(token, owner)?;
                let tracks: Vec<_> = tracks.tracks[..tracks.len]
                    .iter()
                    .map(|v| v.unwrap())
                    .collect();
                Response::Number(db.stage_membership_chunk(draft, &tracks)?)
            }
            Request::Seal(token) => {
                db.seal_membership_snapshot(self.draft(token, owner)?)?;
                Response::Done
            }
            Request::Publish(token) => {
                self.draft(token, owner)?;
                if let (Some(b), Some(id)) = (&self.boundaries, self.draft_destination) {
                    b.collection(id)?;
                }
                Response::Stamp(db.publish_membership_snapshot(self.draft(token, owner)?)?)
            }
            Request::PublishQueue {
                token,
                expected,
                old,
            } => {
                self.draft(token, owner)?;
                if let Some(b) = &self.boundaries {
                    b.selection()?;
                }
                Response::Stamp(db.publish_queue_snapshot(
                    self.draft(token, owner)?,
                    expected,
                    old.as_ref(),
                )?)
            }
            Request::Outcome(token) => {
                Response::Outcome(db.membership_snapshot_outcome(self.draft(token, owner)?)?)
            }
            Request::RecoverOutcome(receipt) => {
                Response::Outcome(db.membership_snapshot_outcome(receipt)?)
            }
            Request::RetireDraft(token) => {
                let draft = self.draft(token, owner)?;
                let outcome = db.discard_membership_snapshot(draft)?;
                db.release_collection_generation(self.draft.as_ref().unwrap().1)?;
                self.draft = None;
                self.draft_destination = None;
                Response::Outcome(outcome)
            }
            Request::Cursor(stamp) => Response::Cursor(db.queue_cursor(stamp)?),
            Request::Checkpoint { stamp, cursor } => {
                db.checkpoint_queue(stamp, cursor.as_ref())?;
                Response::Done
            }
            Request::Select {
                expected,
                target,
                old,
            } => {
                if expected.selected_queue.map(CollectionId::Queue) != Some(target.id)
                    && let Some(b) = &self.boundaries
                {
                    b.selection()?;
                }
                db.select_queue(expected, target, old.as_ref())?;
                Response::Done
            }
            Request::RecordPlaying(stamp) => {
                db.record_queue_playing(stamp)?;
                Response::Done
            }
            Request::Delete { stamp, expected } => {
                if let Some(b) = &self.boundaries {
                    b.collection(stamp.id)?;
                }
                Response::Selected(db.delete_collection(stamp, expected)?)
            }
            Request::Reclaim => Response::Reclaimed(db.cleanup_collection_chunk()?),
            Request::ReclaimStale { after } => {
                Response::StaleReclaimed(db.cleanup_stale_membership_chunk(after)?)
            }
            Request::ReclaimTombstones { after } => {
                Response::TombstonesReclaimed(db.cleanup_tombstone_chunk(after)?)
            }
        })
    }
}

#[cfg(test)]
#[path = "../../dev/tests/collections_worker.rs"]
mod tests;

#[cfg(test)]
#[path = "../../dev/tests/field_worker_routing.rs"]
mod field_worker_tests;
