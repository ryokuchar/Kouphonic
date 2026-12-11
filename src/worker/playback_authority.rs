//! One reserved SQL proof independent of frontend query/result backpressure.
//! Only the decoder/setup owner waits here; the render and UI never call it.
use super::*;
use crate::collections::{CollectionId, CollectionMember, CollectionStamp, CollectionState};
use crate::metadata::technical::Facts;
use crate::playback::typed_transport::boundary;
use std::sync::Weak;

/// Exact original Queue/member/source proof. One predecessor plus one candidate;
/// no collection, source list or history is retained by the render owner.
pub struct BoundaryProof {
    pub session: Weak<boundary::Session>,
    pub authorization: u64,
    pub selected: CollectionState,
    pub stamp: CollectionStamp,
    pub predecessor: CollectionMember,
    pub candidate: Option<(CollectionMember, Facts)>,
}
struct RegisteredBoundary {
    token: BoundaryRegistrationToken,
    session: Weak<boundary::Session>,
    stamp: CollectionStamp,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BoundaryRegistrationToken(u64);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BoundaryRegistrationReceipt {
    pub revision: u64,
    pub token: BoundaryRegistrationToken,
}
static NEXT_BOUNDARY_REGISTRATION: AtomicU64 = AtomicU64::new(1);
/// One original serial-decoder request, independent of render. Root retains
/// its original completion receiver through refusal/cancellation/wake failure.
pub struct BoundaryRegistrationWork {
    pub(crate) track: TrackId,
    pub(crate) facts: Facts,
    pub(crate) proof: BoundaryProof,
    pub(crate) reply: SyncSender<Result<BoundaryRegistrationReceipt, LibraryError>>,
}
impl BoundaryRegistrationWork {
    /// Runs on the original decoder owner, the sole producer of Client work.
    pub(crate) fn execute(self, client: &Client) {
        let session = self.proof.session.upgrade();
        let result = client.register_owned_boundary(self.track, &self.facts, self.proof);
        // A disconnected original receiver cannot retain an invisible renewed
        // registration. Remove only this exact SQL receipt, never its successor.
        if let Err(error) = self.reply.send(result)
            && let (Ok(receipt), Some(session)) = (error.0, session)
        {
            client.retire_owned_boundary(&session, receipt.token);
        }
    }
    pub(crate) fn refuse(self) {
        let _ = self.reply.send(Err(LibraryError::InvalidSource));
    }
}
/// Mutations and registration execute on the original SQL owner. The mutex
/// permits exact client retirement, never output-side lookup or render locking.
#[derive(Default)]
pub(crate) struct BoundaryRegistry {
    slot: Mutex<Option<RegisteredBoundary>>,
    closed: AtomicBool,
    #[cfg(test)]
    before_publication: Arc<crate::playback::device::DeviceTestGate>,
    #[cfg(test)]
    before_registration: Arc<crate::playback::device::DeviceTestGate>,
}
impl BoundaryRegistry {
    pub(super) fn register(
        &self,
        db: &Database,
        track: TrackId,
        facts: Facts,
        proof: BoundaryProof,
    ) -> Result<BoundaryRegistrationReceipt, LibraryError> {
        let session = proof.session.upgrade().ok_or(LibraryError::InvalidSource)?;
        let expected = session.gate.snapshot();
        if expected.authorization() != proof.authorization
            || !matches!(
                expected.state(),
                boundary::State::Ineligible | boundary::State::Eligible
            )
            || proof.predecessor.track != track
            || proof.selected.selected_queue.map(CollectionId::Queue) != Some(proof.stamp.id)
            || db.collection_state()? != proof.selected
            || db.collection_summary(proof.stamp.id)?.stamp != proof.stamp
            || db.membership_ordinal(proof.stamp, track)? != Some(proof.predecessor.ordinal)
            || !db.playback_source_current(track, &facts)?
        {
            return Err(LibraryError::InvalidSource);
        }
        if let Some((member, source)) = &proof.candidate
            && (source.validate().is_err()
                || db.membership_ordinal(proof.stamp, member.track)? != Some(member.ordinal)
                || !db.playback_source_current(member.track, source)?)
        {
            return Err(LibraryError::InvalidSource);
        }
        // A control racing these SQL reads wins by changing this exact word.
        if session.gate.snapshot() != expected {
            return Err(LibraryError::InvalidSource);
        }
        let revision = db.revision()?;
        #[cfg(test)]
        self.before_registration.pass();
        let mut slot = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        if self.closed.load(Ordering::Acquire) || session.gate.snapshot() != expected {
            return Err(LibraryError::Closed);
        }
        let token = BoundaryRegistrationToken(
            NEXT_BOUNDARY_REGISTRATION
                .try_update(Ordering::AcqRel, Ordering::Acquire, |v| v.checked_add(1))
                .map_err(|_| LibraryError::from(crate::collections::CollectionError::Exhausted))?,
        );
        *slot = Some(RegisteredBoundary {
            token,
            session: proof.session,
            stamp: proof.stamp,
        });
        Ok(BoundaryRegistrationReceipt { revision, token })
    }
    fn invalidate_if(
        &self,
        predicate: impl FnOnce(&RegisteredBoundary) -> bool,
    ) -> Result<(), LibraryError> {
        let mut slot = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        let Some(registered) = slot.as_ref() else {
            return Ok(());
        };
        let Some(session) = registered.session.upgrade() else {
            *slot = None;
            return Ok(());
        };
        if predicate(registered) {
            session
                .gate
                .invalidate()
                .map_err(|_| LibraryError::from(crate::collections::CollectionError::Exhausted))?;
            #[cfg(test)]
            self.before_publication.pass();
        }
        Ok(())
    }
    pub(super) fn collection(&self, id: CollectionId) -> Result<(), LibraryError> {
        self.invalidate_if(|r| r.stamp.id == id)
    }
    pub(super) fn selection(&self) -> Result<(), LibraryError> {
        self.invalidate_if(|_| true)
    }
    fn source_mutation(
        &self,
        db: &Database,
        affects: impl FnOnce(
            &Database,
            crate::collections::MembershipGeneration,
        ) -> Result<bool, LibraryError>,
    ) -> Result<(), LibraryError> {
        let context = {
            let slot = self.slot.lock().unwrap_or_else(|e| e.into_inner());
            slot.as_ref().and_then(|r| {
                r.session
                    .upgrade()
                    .map(|s| (Arc::downgrade(&s), r.stamp.generation))
            })
        };
        let Some((session, generation)) = context else {
            return Ok(());
        };
        // Database reads never hold the brief client-retirement mutex.
        if affects(db, generation)? {
            self.invalidate_if(|r| {
                r.stamp.generation == generation && Weak::ptr_eq(&r.session, &session)
            })?;
        }
        Ok(())
    }
    pub(crate) fn track(&self, db: &Database, track: TrackId) -> Result<(), LibraryError> {
        self.source_mutation(db, |db, generation| {
            db.playback_collection_track_affects(generation, track)
        })
    }
    pub(crate) fn object(&self, db: &Database, key: &[u8]) -> Result<(), LibraryError> {
        self.source_mutation(db, |db, generation| {
            db.playback_collection_object_affects(generation, key, false)
        })
    }
    pub(crate) fn seen_object(&self, db: &Database, key: &[u8]) -> Result<(), LibraryError> {
        self.source_mutation(db, |db, generation| {
            db.playback_collection_object_affects(generation, key, true)
        })
    }
    pub(crate) fn source_removal(
        &self,
        db: &Database,
        source: SourceId,
    ) -> Result<(), LibraryError> {
        self.source_mutation(db, |db, generation| {
            db.playback_source_removal_affects(source, generation)
        })
    }
    pub(crate) fn finalize(
        &self,
        db: &Database,
        scan: crate::database::import::RootScan,
    ) -> Result<(), LibraryError> {
        self.source_mutation(db, |db, generation| {
            db.playback_finalize_affects(scan, generation)
        })
    }
    pub(super) fn retire(&self, session: &Arc<boundary::Session>) {
        let mut slot = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        if slot
            .as_ref()
            .is_some_and(|r| Weak::ptr_eq(&r.session, &Arc::downgrade(session)))
        {
            *slot = None;
        }
    }
    fn retire_owned(
        &self,
        session: &Arc<boundary::Session>,
        token: BoundaryRegistrationToken,
    ) -> bool {
        let mut slot = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        if slot
            .as_ref()
            .is_some_and(|r| r.token == token && Weak::ptr_eq(&r.session, &Arc::downgrade(session)))
        {
            *slot = None;
            true
        } else {
            false
        }
    }
    pub(super) fn close(&self) {
        let mut slot = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(session) = slot.as_ref().and_then(|r| r.session.upgrade()) {
            session.gate.cancel();
        }
        self.closed.store(true, Ordering::Release);
        *slot = None;
    }
}

/// One setup admission's SQL revision and canonical raw loudness capture.
/// The SQL owner must obtain this only after the full current-source proof in
/// that same work call. It is never refreshed by ordinary lease rechecks.
#[derive(Debug)]
pub struct SetupCapture {
    pub database_revision: u64,
    pub loudness: crate::eq_contract::CapturedLoudness,
}

#[cfg(test)]
#[path = "../../dev/tests/playback_boundary_authority.rs"]
mod boundary_authority_tests;
#[cfg(test)]
#[path = "../../dev/tests/loudness_capture_transport.rs"]
mod tests;

pub(super) enum ProofReply {
    Check(SyncSender<Result<u64, LibraryError>>),
    Capture(SyncSender<Result<SetupCapture, LibraryError>>),
    Register(
        BoundaryProof,
        SyncSender<Result<BoundaryRegistrationReceipt, LibraryError>>,
    ),
}

pub(super) struct Work {
    pub track: TrackId,
    pub facts: Facts,
    pub reply: ProofReply,
}
#[derive(Default)]
pub(super) struct Mailbox {
    work: Mutex<(bool, Option<Work>)>,
    busy: AtomicBool,
    pub(super) queries: AtomicU64,
}
impl Mailbox {
    #[cfg(test)]
    pub(super) fn install_test_work(&self, work: Work) {
        let mut slot = self.work.lock().unwrap();
        assert!(!slot.0 && slot.1.is_none());
        slot.1 = Some(work);
    }
    pub fn take(&self) -> Option<Work> {
        self.work.lock().unwrap_or_else(|v| v.into_inner()).1.take()
    }
    pub fn close(&self) {
        let mut slot = self.work.lock().unwrap_or_else(|v| v.into_inner());
        slot.0 = true;
        if let Some(work) = slot.1.take() {
            match work.reply {
                ProofReply::Check(reply) => {
                    let _ = reply.send(Err(LibraryError::Closed));
                }
                ProofReply::Capture(reply) => {
                    let _ = reply.send(Err(LibraryError::Closed));
                }
                ProofReply::Register(_, reply) => {
                    let _ = reply.send(Err(LibraryError::Closed));
                }
            }
        }
    }
}
#[derive(Clone)]
pub struct Client {
    control: Arc<Control>,
}
impl LibraryWorker {
    pub fn playback_authority(&self) -> Client {
        Client {
            control: self.control.clone(),
        }
    }
}
impl Client {
    #[cfg(test)]
    pub(crate) fn test_has_owned_boundary(&self, session: &Arc<boundary::Session>, token: BoundaryRegistrationToken) -> bool {
        self.control.boundaries.slot.lock().unwrap_or_else(|e|e.into_inner()).as_ref()
            .is_some_and(|r|r.token==token && Weak::ptr_eq(&r.session,&Arc::downgrade(session)))
    }
    /// Original reserved mailbox proof and registration are one SQL-owner step.
    pub fn register_boundary(
        &self,
        track: TrackId,
        facts: &Facts,
        proof: BoundaryProof,
    ) -> Result<u64, LibraryError> {
        self.register_owned_boundary(track, facts, proof)
            .map(|receipt| receipt.revision)
    }
    pub fn register_owned_boundary(
        &self,
        track: TrackId,
        facts: &Facts,
        proof: BoundaryProof,
    ) -> Result<BoundaryRegistrationReceipt, LibraryError> {
        self.request(track, facts, |reply| ProofReply::Register(proof, reply))
    }
    pub fn retire_owned_boundary(
        &self,
        session: &Arc<boundary::Session>,
        token: BoundaryRegistrationToken,
    ) -> bool {
        self.control.boundaries.retire_owned(session, token)
    }
    /// Legacy/task-final cleanup only. Runtime renewal uses the owned token
    /// above; Session-only retirement must not race a renewed live registration.
    pub fn retire_boundary(&self, session: &Arc<boundary::Session>) {
        self.control.boundaries.retire(session);
    }
    /// Actual SQL proofs, not per-block cached authority observations.
    pub fn proof_queries(&self) -> u64 {
        self.control.proof.queries.load(Ordering::Acquire)
    }
    pub fn generation(&self) -> u64 {
        self.control.db_generation.load(Ordering::Acquire)
    }
    pub fn available(&self) -> bool {
        !self.control.stopping() && !self.control.failed.load(Ordering::Acquire)
    }
    pub fn check(&self, track: TrackId, facts: &Facts) -> Result<u64, LibraryError> {
        self.request(track, facts, ProofReply::Check)
    }
    pub fn capture(&self, track: TrackId, facts: &Facts) -> Result<SetupCapture, LibraryError> {
        self.request(track, facts, ProofReply::Capture)
    }
    fn request<T>(
        &self,
        track: TrackId,
        facts: &Facts,
        reply_kind: impl FnOnce(SyncSender<Result<T, LibraryError>>) -> ProofReply,
    ) -> Result<T, LibraryError> {
        if !self.available() || facts.validate().is_err() {
            return Err(LibraryError::InvalidSource);
        }
        if self
            .control
            .proof
            .busy
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Err(LibraryError::InvalidSource);
        }
        struct Reservation<'a>(&'a AtomicBool);
        impl Drop for Reservation<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Release);
            }
        }
        let _reservation = Reservation(&self.control.proof.busy);
        let (reply, rx) = mpsc::sync_channel(1);
        {
            let mut slot = self
                .control
                .proof
                .work
                .lock()
                .unwrap_or_else(|v| v.into_inner());
            if slot.0 || slot.1.is_some() || !self.available() {
                return Err(LibraryError::Closed);
            }
            slot.1 = Some(Work {
                track,
                facts: facts.clone(),
                reply: reply_kind(reply),
            });
        }
        self.control.notify();
        // Shutdown/owner panic drains the reservation. No detached response or
        // synthetic success on a cancel flag; actual SQL owner completion wins.
        rx.recv().map_err(|_| LibraryError::WorkerPanicked)?
    }
}
