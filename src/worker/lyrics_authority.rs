//! Reserved playing-source lyric RPC on the original SQL owner. The caller
//! rechecks current playback session/document independently before publication.
use super::*;
use crate::import_source::IdentifiedSource;
use std::sync::Weak;

pub const MAX_SOURCE_KEY_BYTES: usize = 128;
/// One lane reserves this logical source capacity before SQL. Windows OsString
/// uses an encoded representation distinct from the original UTF16LE blob.
pub const SOURCE_RESERVED_BYTES: usize = 3 * crate::import_source::MAX_PATH_BYTES
    + MAX_SOURCE_KEY_BYTES
    + crate::settings::MAX_SETTINGS_BYTES
    + crate::library_fields::MAX_VALUE_BYTES;

#[derive(Clone, Copy, Debug)]
pub struct Request {
    pub request_id: u64,
    pub document: crate::lyrics_contract::DocumentIdentity,
    pub expected_metadata_revision: Option<u64>,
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
    pub request_id: u64,
    pub document: crate::lyrics_contract::DocumentIdentity,
    pub metadata_revision: Option<u64>,
    pub database_generation: Option<u64>,
    pub policy_document: Option<Arc<[u8]>>,
    pub roles: Option<crate::library_fields::ApplicationTextRoles>,
    pub selected_text: Option<crate::library_fields::RoleText>,
    observation: Observation,
    reservation: Option<Reservation>,
}
impl Reply {
    /// Borrow while this unique Reply holds the lane reservation. A bounded
    /// source copy for Core::load belongs to the lyric owner's source budget.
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
pub(super) struct Work {
    request: Request,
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
    fn reply(&self, metadata_revision: Option<u64>, observation: Observation) -> Reply {
        Reply {
            request_id: self.request.request_id,
            document: self.request.document,
            metadata_revision,
            database_generation: None,
            policy_document: None,
            roles: None,
            selected_text: None,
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
    pub(super) fn execute(&self, db: &Database) {
        let result = (|| {
            if self.cancel.flag().load(Ordering::Acquire) {
                return Ok(self.reply(None, Observation::Cancelled));
            }
            if self.request.request_id == 0 || !self.request.document.valid() {
                return Ok(self.reply(None, Observation::Stale));
            }
            let Some((revision, source)) = db.lyric_source(self.request.document.track)? else {
                return Ok(self.reply(None, Observation::Unavailable));
            };
            if self
                .request
                .expected_metadata_revision
                .is_some_and(|r| r != revision)
            {
                return Ok(self.reply(Some(revision), Observation::Stale));
            }
            let mut reply = self.reply(Some(revision), Observation::Current(source));
            let registry = db.active_field_registry()?;
            reply.roles = Some(registry.roles.clone());
            reply.selected_text = Some(db.lyric_role_text(self.request.document.track)?);
            reply.policy_document = Some(db.active_field_document()?.into());
            reply.database_generation = Some(db.revision()?);
            Ok(reply)
        })();
        self.finish(result);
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
    pub fn lyrics_authority(&self) -> Client {
        Client {
            control: self.control.clone(),
        }
    }
}
impl Client {
    /// Synchronous only on the lyric I/O owner. One request/in-flight/reply
    /// total. A started SQL call retains its original waiter until completion.
    pub fn resolve(&self, request: Request, cancel: &Cancellation) -> Result<Reply, LibraryError> {
        let bare = |observation| Reply {
            request_id: request.request_id,
            document: request.document,
            metadata_revision: None,
            database_generation: None,
            policy_document: None,
            roles: None,
            selected_text: None,
            observation,
            reservation: None,
        };
        if cancel.flag().load(Ordering::Acquire) {
            return Ok(bare(Observation::Cancelled));
        }
        if self.control.stopping() {
            return Ok(bare(Observation::Closed));
        }
        let mailbox = &self.control.lyrics;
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
                request,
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
