//! One reserved table-artwork RPC on the existing SQL owner. This is independent
//! of collection/playback reply polling; only the artwork owner may block here.
use super::*;
use crate::{
    collections::CollectionError,
    import_source::IdentifiedSource,
    metadata::artwork::{DemandStamp, DiskCheck, SourceObservation, background::{Advance, Pass}},
    worker::collections::selection::{ScopeStamp, ScopeToken},
};
use std::sync::Weak;

pub const MAX_SOURCE_KEY_BYTES: usize = 128;
/// One lane reserves this logical source capacity before SQL. Windows OsString
/// uses an encoded representation distinct from the original UTF16LE blob.
pub const SOURCE_RESERVED_BYTES: usize =
    3 * crate::import_source::MAX_PATH_BYTES + MAX_SOURCE_KEY_BYTES;

#[derive(Clone, Copy, Debug)]
pub struct Request {
    pub request_id: u64,
    pub scope: Option<ScopeToken>,
    pub demand: DemandStamp,
}
#[derive(Debug)]
pub enum Observation {
    Current(IdentifiedSource),
    Stale,
    Unavailable,
    Cancelled,
    Closed,
    Busy,
}
#[derive(Debug)]
pub struct Reply {
    fill_token: Option<crate::metadata::artwork::background::Token>,
    fill_idle: bool,
    fill_progress: bool,
    fill_ack: bool,
    fill_track: Option<crate::query::TrackId>,
    fill_registered: bool,
    checkpoint_revision: Option<u64>,
    pub request_id: u64,
    pub demand: DemandStamp,
    pub stamp: Option<ScopeStamp>,
    observation: Observation,
    reservation: Option<Reservation>,
}
impl Reply {
    pub fn fill_token(&self) -> Option<crate::metadata::artwork::background::Token> { self.fill_token }
    pub fn fill_idle(&self) -> bool { self.fill_idle }
    pub fn fill_progress(&self) -> bool { self.fill_progress }
    pub fn fill_track(&self) -> Option<crate::query::TrackId> { self.fill_track }
    pub fn fill_registered(&self) -> bool { self.fill_registered }
    /// Borrow while this unique Reply holds the lane reservation. A bounded
    /// source copy for Core::load belongs to the artwork owner's source budget.
    pub fn observation(&self) -> &Observation {
        &self.observation
    }
}
#[derive(Debug)]
struct Reservation(Arc<AtomicBool>);
impl Drop for Reservation {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}
#[derive(Default)]
struct CancelState {
    cancelled: AtomicBool,
    waiter: Mutex<Option<Weak<Event>>>,
}
/// One cancellation identity per demand incarnation. Replacement/retirement/
/// shutdown calls cancel(); it wakes a real RPC wait and the image loader may
/// borrow flag(). Never reset/reuse a cancelled identity for a new demand.
#[derive(Clone, Default)]
pub struct Cancellation(Arc<CancelState>);
impl Cancellation {
    pub fn flag(&self) -> &AtomicBool {
        &self.0.cancelled
    }
    pub fn cancel(&self) {
        self.0.cancelled.store(true, Ordering::Release);
        let event = self
            .0
            .waiter
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .and_then(Weak::upgrade);
        if let Some(event) = event {
            let _guard = event.state.lock().unwrap_or_else(|e| e.into_inner());
            event.wake.notify_all();
        }
    }
}
#[derive(Default)]
struct EventState {
    finished: bool,
    result: Option<Result<Reply, LibraryError>>,
}
#[derive(Default)]
struct Event {
    state: Mutex<EventState>,
    wake: Condvar,
}
#[derive(Clone, Copy)]
enum FillWork {
    Resolve(crate::metadata::artwork::background::Token, Option<crate::query::TrackId>),
    Ack(crate::metadata::artwork::background::Token, Advance),
}
impl FillWork {
    fn token(self) -> crate::metadata::artwork::background::Token {
        match self { Self::Resolve(token, _) | Self::Ack(token, _) => token }
    }
}
pub(super) struct Work {
    fill: Option<FillWork>,
    visible_check: Option<(Pass, SourceObservation)>,
    checkpoint: bool,
    request: Request,
    target: Option<crate::metadata::artwork::DisplayTarget>,
    expected_generation: Option<u64>,
    generation: crate::metadata::artwork::Generation,
    cancel: Cancellation,
    event: Arc<Event>,
}
#[derive(Default)]
struct Slot {
    closed: bool,
    pending: Option<Work>,
}
#[derive(Default)]
pub(super) struct Mailbox {
    slot: Mutex<Slot>,
    busy: Arc<AtomicBool>,
    #[cfg(test)]
    pub(super) step_gate: Arc<crate::playback::device::DeviceTestGate>,
}
impl Mailbox {
    pub(super) fn take(&self) -> Option<Work> {
        self.slot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pending
            .take()
    }
    pub(super) fn close(&self) {
        let work = {
            let mut slot = self.slot.lock().unwrap_or_else(|e| e.into_inner());
            slot.closed = true;
            slot.pending.take()
        };
        if let Some(work) = work {
            work.finish(Ok(work.reply(None, Observation::Closed)));
        }
    }
}
impl Work {
    fn reply(&self, stamp: Option<ScopeStamp>, observation: Observation) -> Reply {
        Reply {
            fill_token: None, fill_idle: false, fill_progress: false, fill_ack: false,
            fill_track: None, fill_registered: false,
            checkpoint_revision: None,
            request_id: self.request.request_id,
            demand: self.request.demand,
            stamp,
            observation,
            reservation: None,
        }
    }
    fn finish(&self, reply: Result<Reply, LibraryError>) {
        let mut state = self.event.state.lock().unwrap_or_else(|e| e.into_inner());
        state.result = Some(reply);
        state.finished = true;
        self.event.wake.notify_all();
    }
    pub(super) fn execute(
        &self,
        db: &Database,
        control: &Control,
        selection: &collections::selection::State,
    ) -> Result<(), LibraryError> {
        let result = (|| {
            if self.cancel.flag().load(Ordering::Acquire) {
                return Ok(self.reply(None, Observation::Cancelled));
            }
            if self.checkpoint {
                let revision = db.checkpoint_artwork_cache_invalidation()?;
                control.db_generation.store(revision, Ordering::Release);
                let mut reply = self.reply(None, Observation::Stale);
                reply.checkpoint_revision = Some(revision);
                return Ok(reply);
            }
            let owner = control.identity;
            if self
                .expected_generation
                .is_some_and(|g| g != self.generation.current())
            {
                return Ok(self.reply(None, Observation::Stale));
            }
            let request = self.request;
            if let Some(fill) = self.fill {
                let mut token = fill.token();
                if !control.imports.thumbnail_fill.current(token) {
                    return Ok(self.reply(None, Observation::Stale));
                }
                if token.cleanup_only {
                    if !matches!(fill, FillWork::Resolve(_, None)) {
                        return Ok(self.reply(None, Observation::Stale));
                    }
                    let more = db.thumbnail_fill_cleanup(token.cohort)?;
                    let mut reply = self.reply(None, Observation::Unavailable);
                    reply.fill_idle = !more; reply.fill_progress = more;
                    return Ok(reply);
                }
                if db.revision()? != token.revision { return Ok(self.reply(None, Observation::Stale)); }
                if let FillWork::Ack(_, advance) = fill {
                    let mut reply = self.reply(None, Observation::Stale);
                    reply.fill_token = Some(token);
                    let (ack, counted) = db.thumbnail_fill_advance(token, advance)?;
                    reply.fill_ack = ack;
                    if counted {
                        control.imports.thumbnail_fill.acknowledged_track(token);
                    }
                    return Ok(reply);
                }
                let FillWork::Resolve(_, exact) = fill else { unreachable!() };
                if token.scope.source == 0 {
                    let (scope, cleanup) = db.thumbnail_fill_pending(token)?;
                    let Some((scope, request)) = scope else {
                        let mut reply = self.reply(None, Observation::Unavailable);
                        reply.fill_idle = !cleanup; reply.fill_progress = cleanup;
                        return Ok(reply);
                    };
                    let Some(bound) = control.imports.thumbnail_fill.bind(token, scope, request) else {
                        return Ok(self.reply(None, Observation::Stale));
                    };
                    token = bound;
                } else if !db.thumbnail_fill_current(token)? {
                    return Ok(self.reply(None, Observation::Stale));
                }
                let (registered, track) = if let Some(track) = exact {
                    if track.get() <= token.scope.after || track.get() > token.scope.ceiling {
                        return Ok(self.reply(None, Observation::Stale));
                    }
                    (true, Some(track))
                } else {
                    let (track, after) = db.thumbnail_fill_next(token)?;
                    if track.is_none() && after > token.scope.after {
                        let mut reply = self.reply(None, Observation::Stale);
                        if control.imports.thumbnail_fill.current(token) {
                            reply.fill_progress = db.thumbnail_fill_ack(token, after, false)?;
                            reply.fill_token = Some(token);
                        }
                        return Ok(reply);
                    }
                    (track.is_some() || db.thumbnail_fill_registered(token.scope.source)?, track)
                };
                let mut reply = if let Some(track) = track {
                    let source = db.thumbnail_fill_source(token.scope.source, track)?;
                    let mut reply = self.reply(None, source.map_or(Observation::Unavailable, Observation::Current));
                    reply.fill_track = Some(track); reply
                } else { self.reply(None, Observation::Unavailable) };
                reply.fill_registered = registered;
                reply.fill_token = Some(token);
                return Ok(reply);
            }
            let Some(token) = request.scope else {
                let Some(target) = &self.target else {
                    return Ok(self.reply(None, Observation::Stale));
                };
                if request.demand.table_scope != 0
                    || request.demand.track_id != target.track
                    || db.revision()? != target.database
                {
                    return Ok(self.reply(None, Observation::Stale));
                }
                let source = db.lyric_source(target.track)?;
                let observation = match source {
                    Some((_, source))
                        if crate::metadata::artwork::SourceObservation::from_source(&source)
                            == target.source =>
                    {
                        Observation::Current(source)
                    }
                    Some(_) => Observation::Stale,
                    None => Observation::Unavailable,
                };
                return Ok(self.reply(None, observation));
            };
            let Ok(scope) = selection.scope(token, owner) else {
                return Ok(self.reply(None, Observation::Stale));
            };
            let stamp = selection.stamp(token, owner)?;
            if request.demand.library_revision != stamp.library_revision
                || request.demand.content_revision != stamp.content_revision()
                || request.demand.table_scope != token.table_scope()
            {
                return Ok(self.reply(Some(stamp), Observation::Stale));
            }
            let observation = match db.table_source(scope, request.demand.track_id) {
                Ok(source) => Observation::Current(source),
                Err(LibraryError::Io(ref error))
                    if error
                        .get_ref()
                        .and_then(|e| e.downcast_ref::<CollectionError>())
                        .is_some_and(|e| {
                            matches!(
                                e,
                                CollectionError::Stale | CollectionError::MissingCollection
                            )
                        }) =>
                {
                    Observation::Stale
                }
                Err(LibraryError::InvalidSource) => Observation::Unavailable,
                Err(error) => return Err(error),
            };
            let background = &control.imports.thumbnail_fill;
            if let (Some((pass, checked)), Observation::Current(source)) = (&self.visible_check, &observation)
                && checked.matches(source)
                && !self.cancel.flag().load(Ordering::Acquire)
                && self.expected_generation == Some(self.generation.current())
                && background.foreground_current(*pass)
            {
                match db.thumbnail_visible_checked(*pass, request.demand.track_id) {
                    Ok(true) => background.acknowledged_foreground(*pass),
                    Ok(false) => (),
                    Err(error @ LibraryError::RuntimeCleanup { .. }) => return Err(error),
                    Err(error) => background.foreground_error(*pass, &error.to_string()),
                }
            }
            Ok(self.reply(Some(stamp), observation))
        })();
        // A real SQL error remains an error; a later invalidation never hides it.
        let result = match result {
            Ok(ref reply)
                if !reply.fill_ack
                    && (self.fill.is_some_and(|work| !control.imports.thumbnail_fill.current(reply.fill_token.unwrap_or(work.token())))
                        || self.expected_generation.is_some_and(|g| g != self.generation.current())) =>
            {
                Ok(self.reply(None, Observation::Stale))
            }
            other => other,
        };
        if let Err(error) = &result
            && matches!(error, LibraryError::RuntimeCleanup { .. })
        {
            control.terminate(error);
            self.finish(Err(LibraryError::Closed));
            return result.map(|_| ());
        }
        self.finish(result);
        Ok(())
    }
}
// A panic after take must wake the original waiter before SQL-owner shutdown.
impl Drop for Work {
    fn drop(&mut self) {
        let mut state = self.event.state.lock().unwrap_or_else(|e| e.into_inner());
        if !state.finished {
            state.finished = true;
            state.result = Some(Err(LibraryError::WorkerPanicked));
            self.event.wake.notify_all();
        }
    }
}
#[derive(Clone)]
pub struct Client {
    control: Arc<Control>,
}
impl LibraryWorker {
    pub fn artwork_generation(&self) -> u64 {
        self.control.imports.artwork_epoch()
    }
    pub fn artwork_authority(&self) -> Client {
        Client {
            control: self.control.clone(),
        }
    }
}
impl Client {
    pub fn fill_control(&self) -> Arc<crate::metadata::artwork::background::Control> {
        self.control.imports.thumbnail_fill.clone()
    }
    pub fn fill_environment(&self) -> (u64, u64) {
        (self.generation_clock().current(), self.control.db_generation.load(Ordering::Acquire))
    }
    pub fn resolve_fill(&self, request_id: u64, token: crate::metadata::artwork::background::Token,
        exact: Option<crate::query::TrackId>, cancel: &Cancellation) -> Result<Reply, LibraryError> {
        self.resolve_inner_fill(Request { request_id, scope: None, demand: DemandStamp {
            track_id: exact.unwrap_or(crate::query::TrackId::new(1)?), library_revision: token.revision,
            content_revision: 0, table_scope: 0, demand_epoch: request_id,
        } }, cancel, None, (!token.cleanup_only).then_some(token.generation), false, Some(FillWork::Resolve(token, exact)), None)
    }
    pub fn finish_fill(&self, request_id: u64, token: crate::metadata::artwork::background::Token,
        advance: Advance, cancel: &Cancellation) -> Result<bool, LibraryError> {
        let reply = self.resolve_inner_fill(Request { request_id, scope: None, demand: DemandStamp {
            track_id: crate::query::TrackId::new(1)?, library_revision: token.revision,
            content_revision: 0, table_scope: 0, demand_epoch: request_id,
        } }, cancel, None, Some(token.generation), false, Some(FillWork::Ack(token, advance)), None)?;
        // A stale/cancelled receipt leaves the SQL row eligible; it never
        // manufactures progress. The original waiter still retires normally.
        Ok(reply.fill_ack)
    }
    pub fn cache_paths(&self) -> Option<crate::storage::AppPaths> {
        self.control.artwork_paths.clone()
    }
    pub fn cache_installation(&self) -> Arc<crate::ownership::InstallationGuard> {
        self.control
            .artwork_installation
            .as_ref()
            .expect("original admitted installation")
            .clone()
    }
    pub fn generation_clock(&self) -> crate::metadata::artwork::Generation {
        self.control.imports.artwork_clock()
    }
    /// Synchronous only on the table artwork owner. One request/in-flight/reply
    /// total. A started SQL call retains its original waiter until completion.
    pub fn resolve(&self, request: Request, cancel: &Cancellation) -> Result<Reply, LibraryError> {
        self.resolve_inner(request, cancel, None, None, false)
    }
    pub fn resolve_card(
        &self,
        request: Request,
        target: crate::metadata::artwork::DisplayTarget,
        cancel: &Cancellation,
    ) -> Result<Reply, LibraryError> {
        self.resolve_inner(
            request,
            cancel,
            Some(target),
            Some(request.demand.library_revision),
            false,
        )
    }
    pub fn resolve_at_generation(
        &self,
        request: Request,
        target: Option<crate::metadata::artwork::DisplayTarget>,
        generation: u64,
        cancel: &Cancellation,
    ) -> Result<Reply, LibraryError> {
        self.resolve_inner(request, cancel, target, Some(generation), false)
    }
    pub fn resolve_visible_checked(
        &self,
        request: Request,
        generation: u64,
        pass: Pass,
        check: &DiskCheck,
        cancel: &Cancellation,
    ) -> Result<Reply, LibraryError> {
        let visible_check = (check.stamp == request.demand && check.generation == generation)
            .then(|| (pass, check.observation.clone()));
        self.resolve_inner_fill(request, cancel, None, Some(generation), false, None, visible_check)
    }
    /// No source grant is issued. The original SQL receipt proves the durable
    /// revision advanced before artwork fallback proceeds after marker failure.
    pub fn checkpoint_cache_invalidation(
        &self,
        request_id: u64,
        cancel: &Cancellation,
    ) -> Result<u64, LibraryError> {
        let request = Request {
            request_id,
            scope: None,
            demand: DemandStamp {
                track_id: crate::query::TrackId::new(1)?,
                library_revision: 0,
                content_revision: 0,
                table_scope: 0,
                demand_epoch: 0,
            },
        };
        let reply = self.resolve_inner(request, cancel, None, None, true)?;
        if let Some(revision) = reply.checkpoint_revision {
            return Ok(revision);
        }
        Err(match reply.observation {
            Observation::Closed => LibraryError::Closed,
            Observation::Busy => io::Error::new(
                io::ErrorKind::WouldBlock,
                "Thumbnail invalidation checkpoint lane is busy",
            )
            .into(),
            Observation::Cancelled => io::Error::new(
                io::ErrorKind::Interrupted,
                "Thumbnail invalidation checkpoint was cancelled before execution",
            )
            .into(),
            _ => LibraryError::InvalidImport,
        })
    }
    fn resolve_inner(
        &self,
        request: Request,
        cancel: &Cancellation,
        target: Option<crate::metadata::artwork::DisplayTarget>,
        expected_generation: Option<u64>,
        checkpoint: bool,
    ) -> Result<Reply, LibraryError> {
        self.resolve_inner_fill(request, cancel, target, expected_generation, checkpoint, None, None)
    }
    fn resolve_inner_fill(&self, request: Request, cancel: &Cancellation,
        target: Option<crate::metadata::artwork::DisplayTarget>, expected_generation: Option<u64>,
        checkpoint: bool,
        fill: Option<FillWork>, visible_check: Option<(Pass, SourceObservation)>,
    ) -> Result<Reply, LibraryError> {
        let bare = |observation| Reply {
            fill_token: None, fill_idle: false, fill_progress: false, fill_ack: false,
            fill_track: None, fill_registered: false,
            checkpoint_revision: None,
            request_id: request.request_id,
            demand: request.demand,
            stamp: None,
            observation,
            reservation: None,
        };
        if cancel.flag().load(Ordering::Acquire) {
            return Ok(bare(Observation::Cancelled));
        }
        if self.control.stopping() {
            return Ok(bare(Observation::Closed));
        }
        let mailbox = &self.control.artwork;
        if mailbox
            .busy
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Ok(bare(Observation::Busy));
        }
        let reservation = Reservation(mailbox.busy.clone());
        let event = Arc::new(Event::default());
        *cancel.0.waiter.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::downgrade(&event));
        {
            let mut slot = mailbox.slot.lock().unwrap_or_else(|e| e.into_inner());
            if slot.closed || self.control.stopping() {
                return Ok(bare(Observation::Closed));
            }
            slot.pending = Some(Work {
                fill,
                visible_check,
                checkpoint,
                request,
                target,
                expected_generation,
                generation: self.generation_clock(),
                cancel: cancel.clone(),
                event: event.clone(),
            });
        }
        self.control.notify();
        let mut state = event.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(result) = state.result.take() {
                // Completion retires the original SQL owner even when demand
                // cancellation/shutdown wins presentation at the same instant.
                // An unrelated SQL/storage error remains an error; a later
                // cancel flag cannot relabel failure as benign retirement.
                let mut reply = result?;
                // Applied SQL receipts survive later cancellation. They issue
                // no source/publication grant.
                if reply.fill_ack || (checkpoint && reply.checkpoint_revision.is_some()) {
                    reply.reservation = Some(reservation);
                    return Ok(reply);
                }
                return if self.control.stopping() {
                    Ok(bare(Observation::Closed))
                } else if cancel.flag().load(Ordering::Acquire) {
                    Ok(bare(Observation::Cancelled))
                } else {
                    reply.reservation = Some(reservation);
                    Ok(reply)
                };
            }
            if cancel.flag().load(Ordering::Acquire) {
                let retracted = {
                    let mut slot = mailbox.slot.lock().unwrap_or_else(|e| e.into_inner());
                    if slot
                        .pending
                        .as_ref()
                        .is_some_and(|w| Arc::ptr_eq(&w.event, &event))
                    {
                        slot.pending.take()
                    } else {
                        None
                    }
                };
                if let Some(work) = retracted {
                    // Set terminal state before Work drop. This request never
                    // started, so its SQL owner and reservation can retire now.
                    state.result = Some(Ok(bare(Observation::Cancelled)));
                    state.finished = true;
                    drop(state);
                    drop(work);
                    return Ok(bare(Observation::Cancelled));
                }
                // Already taken: wait for actual original SQL completion. The
                // caller still owns this reservation; no detached second RPC.
            }
            state = event.wake.wait(state).unwrap_or_else(|e| e.into_inner());
        }
    }
}

/// Composition adapter contract. Bind the exact registered ScopeToken, then
/// resolve before load AND freshly after every load/cache hit with the same
/// demand. Keep the verified image PublicationPin through UI commit/discard.
/// The table owner must pass Cancellation (and call cancel on replacement),
/// rather than only an AtomicBool, to wake blocking authority waits.
pub struct SourceAuthority {
    client: Client,
    scope: ScopeToken,
    next_request: u64,
}
impl SourceAuthority {
    pub fn new(client: Client, scope: ScopeToken) -> Self {
        Self {
            client,
            scope,
            next_request: 0,
        }
    }
    pub fn resolve(
        &mut self,
        demand: DemandStamp,
        cancel: &Cancellation,
    ) -> Result<Reply, LibraryError> {
        self.next_request = self
            .next_request
            .checked_add(1)
            .ok_or(CollectionError::Exhausted)?;
        self.client.resolve(
            Request {
                request_id: self.next_request,
                scope: Some(self.scope),
                demand,
            },
            cancel,
        )
    }
}

#[cfg(test)]
#[path = "../../dev/tests/artwork_authority.rs"]
mod tests;
