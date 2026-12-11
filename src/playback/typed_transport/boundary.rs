//! GPL-3.0-only. Bounded scalar cutoff primitives. Original owners authenticate
//! descriptors/End facts; this module never resolves SQL, sources or PCM.
use std::sync::{
    Arc, OnceLock, Weak,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

const STATE_BITS: u32 = 4;
pub const MAX_AUTHORIZATION: u64 = u64::MAX >> STATE_BITS;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u64)]
pub enum State {
    Ineligible = 1,
    Eligible = 2,
    Committed = 3,
    PolicyDraining = 4,
    Canceled = 5,
    ClosedAtTerminal = 6,
    CommittedCanceled = 7,
    DrainingCanceled = 8,
    PolicyPublishing = 9,
    DrainingPublishing = 10,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Exhausted,
    Stale,
    Invalid,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Snapshot(u64);
impl Snapshot {
    pub fn authorization(self) -> u64 {
        self.0 >> STATE_BITS
    }
    pub fn state(self) -> State {
        match self.0 & 15 {
            1 => State::Ineligible,
            2 => State::Eligible,
            3 => State::Committed,
            4 => State::PolicyDraining,
            5 => State::Canceled,
            6 => State::ClosedAtTerminal,
            7 => State::CommittedCanceled,
            8 => State::DrainingCanceled,
            9 => State::PolicyPublishing,
            10 => State::DrainingPublishing,
            _ => unreachable!("only validated gate states are published"),
        }
    }
    fn with(self, state: State) -> Self {
        Self((self.authorization() << STATE_BITS) | state as u64)
    }
    pub fn committed(self) -> bool {
        matches!(self.state(), State::Committed | State::CommittedCanceled)
    }
    pub fn policy_draining(self) -> bool {
        matches!(
            self.state(),
            State::PolicyDraining | State::DrainingCanceled | State::DrainingPublishing
        )
    }
}
fn snapshot(serial: u64, state: State) -> Result<Snapshot, Error> {
    if serial == 0 {
        return Err(Error::Invalid);
    }
    if serial > MAX_AUTHORIZATION {
        return Err(Error::Exhausted);
    }
    Ok(Snapshot((serial << STATE_BITS) | state as u64))
}

/// One original boundary. Descriptor storage is separately immutable/charged.
/// Output performs one CAS per attempt; only non-render publishers retry.
pub struct Gate {
    word: AtomicU64,
}
/// Sole policy publisher. Dropping an unfinished publication fails closed;
/// render never waits on a mutex or closes terminal against an intermediate word.
pub struct PolicyPublication<'a> {
    gate: &'a Gate,
    pending: bool,
}
impl PolicyPublication<'_> {
    pub fn finish(mut self) -> Result<(), Error> {
        let mut old = self.gate.snapshot();
        while self.pending {
            let state = match old.state() {
                State::PolicyPublishing => State::Ineligible,
                State::DrainingPublishing => State::PolicyDraining,
                State::Canceled
                | State::DrainingCanceled
                | State::CommittedCanceled
                | State::ClosedAtTerminal => {
                    self.pending = false;
                    return Ok(());
                }
                _ => return Err(Error::Stale),
            };
            match self.gate.cas(old, old.with(state)) {
                Ok(_) => self.pending = false,
                Err(actual) => old = actual,
            }
        }
        Ok(())
    }
}
impl Drop for PolicyPublication<'_> {
    fn drop(&mut self) {
        if self.pending {
            self.gate.cancel();
        }
    }
}
/// Prepared with the original physical task, before it can run. The original
/// non-render owners register its weak handle and exact proof before enabling.
/// Renderer reads a direct handle; activation allocates nothing on render.
pub struct Session {
    pub gate: Arc<Gate>,
    #[cfg(test)]
    pub(crate) successor_commit_test_gate: Arc<crate::playback::test_hooks::Gate>,
    #[cfg(test)]
    pub(crate) decoder_terminal_pump_test_gate: Arc<crate::playback::test_hooks::Gate>,
    #[cfg(test)]
    pub(crate) terminal_policy_test_gate: Arc<crate::playback::test_hooks::Gate>,
    policy: OnceLock<Arc<Policy>>,
    enabled: AtomicBool,
    // Original output event only. Weak prevents an externally retained boundary
    // from retaining its retired kernel event/payload; no second event exists.
    output_wake: OnceLock<Weak<dyn crate::playback::session::Signal>>,
    activation_notification_error: OnceLock<crate::playback::typed_transport::Error>,
    terminal_policy: AtomicU64,
    settings_halt_policy: AtomicU64,
    committed_source: AtomicU64,
    discard_request: AtomicU64,
    discard_rendered: AtomicU64,
    discard_processing: AtomicU64,
    discard_native: AtomicU64,
    discard_completed: AtomicU64,
    discard_unopened: AtomicU64,
    physical_finish: AtomicBool,
}
impl Session {
    pub fn new() -> Result<Self, Error> {
        Ok(Self {
            gate: Arc::new(Gate::new(1)?),
            #[cfg(test)]
            successor_commit_test_gate: Arc::default(),
            #[cfg(test)]
            decoder_terminal_pump_test_gate: Arc::default(),
            #[cfg(test)]
            terminal_policy_test_gate: Arc::default(),
            policy: OnceLock::new(),
            enabled: AtomicBool::new(false),
            output_wake: OnceLock::new(),
            activation_notification_error: OnceLock::new(),
            terminal_policy: AtomicU64::new(0),
            settings_halt_policy: AtomicU64::new(0),
            committed_source: AtomicU64::new(0),
            discard_request: AtomicU64::new(0),
            discard_rendered: AtomicU64::new(0),
            discard_processing: AtomicU64::new(0),
            discard_native: AtomicU64::new(0),
            discard_completed: AtomicU64::new(0),
            discard_unopened: AtomicU64::new(0),
            physical_finish: AtomicBool::new(false),
        })
    }
    pub fn with_policy(gate: Arc<Gate>, policy: Arc<Policy>) -> Self {
        let slot = OnceLock::new();
        let _ = slot.set(policy);
        Self {
            gate,
            #[cfg(test)]
            successor_commit_test_gate: Arc::default(),
            #[cfg(test)]
            decoder_terminal_pump_test_gate: Arc::default(),
            #[cfg(test)]
            terminal_policy_test_gate: Arc::default(),
            policy: slot,
            enabled: AtomicBool::new(true),
            output_wake: OnceLock::new(),
            activation_notification_error: OnceLock::new(),
            terminal_policy: AtomicU64::new(0),
            settings_halt_policy: AtomicU64::new(0),
            committed_source: AtomicU64::new(0),
            discard_request: AtomicU64::new(0),
            discard_rendered: AtomicU64::new(0),
            discard_processing: AtomicU64::new(0),
            discard_native: AtomicU64::new(0),
            discard_completed: AtomicU64::new(0),
            discard_unopened: AtomicU64::new(0),
            physical_finish: AtomicBool::new(false),
        }
    }
    /// Bind once during original serial preparation, before Task/Port escapes.
    /// Borrowing/downgrading allocates no new Signal/event/callback payload.
    pub(crate) fn install_output_wake(
        &self,
        signal: &Arc<dyn crate::playback::session::Signal>,
    ) -> Result<(), Error> {
        self.output_wake
            .set(Arc::downgrade(signal))
            .map_err(|_| Error::Stale)
    }
    fn activation_signal(
        &self,
    ) -> Result<Option<Arc<dyn crate::playback::session::Signal>>, Error> {
        self.output_wake
            .get()
            .map(|wake| wake.upgrade().ok_or(Error::Stale))
            .transpose()
    }
    fn notify_activation(&self, signal: Option<Arc<dyn crate::playback::session::Signal>>) {
        if let Some(signal) = signal
            && let Err(error) = signal.wake()
        {
            // Activation is already committed. Preserve its exact first failed
            // notification without undoing/replaying accepted registration.
            let _ = self.activation_notification_error.set(error);
        }
    }
    /// A successful activation remains accepted even if notification failed.
    /// Root retains its original registration/token, observes this error, and
    /// cancels/retires that same task; it must not replay successful activation.
    pub(crate) fn activation_notification_error(
        &self,
    ) -> Option<crate::playback::typed_transport::Error> {
        self.activation_notification_error.get().copied()
    }
    pub(crate) const ACTIVATION_WAKE_INLINE_BYTES: usize =
        std::mem::size_of::<OnceLock<Weak<dyn crate::playback::session::Signal>>>()
            + std::mem::size_of::<OnceLock<crate::playback::typed_transport::Error>>();
    /// Caller has already registered this exact task under frontend/SQL
    /// authority serialization. A canceled task cannot be revived by activation.
    pub fn activate(&self, policy: Arc<Policy>) -> Result<(), Error> {
        let signal = self.activation_signal()?;
        if let Some(old) = self.policy.get() {
            if !Arc::ptr_eq(old, &policy) {
                return Err(Error::Stale);
            }
        } else {
            self.policy.set(policy).map_err(|_| Error::Stale)?;
        }
        if !matches!(
            self.gate.snapshot().state(),
            State::Ineligible | State::Eligible
        ) {
            return Err(Error::Stale);
        }
        self.enabled.store(true, Ordering::SeqCst);
        self.notify_activation(signal);
        Ok(())
    }
    pub fn enabled(&self) -> bool {
        self.enabled.load(Ordering::SeqCst)
    }
    /// Frontend holds its original command/registration guard. SQL may still
    /// revoke concurrently: this exact no-change CAS is the activation cut.
    /// A later revoke remains in the gate and is never replaced by activation.
    pub fn activate_captured(
        &self,
        expected: Snapshot,
        policy: Arc<Policy>,
        word: PolicyWord,
    ) -> Result<(), Error> {
        let signal = self.activation_signal()?;
        if !matches!(expected.state(), State::Ineligible | State::Eligible)
            || policy.load() != word
            || self.physical_finished()
        {
            return Err(Error::Stale);
        }
        if let Some(old) = self.policy.get() {
            if !Arc::ptr_eq(old, &policy) {
                return Err(Error::Stale);
            }
        } else {
            self.policy.set(policy.clone()).map_err(|_| Error::Stale)?;
        }
        if policy.load() != word {
            return Err(Error::Stale);
        }
        self.gate
            .cas(expected, expected)
            .map_err(|_| Error::Stale)?;
        self.enabled.store(true, Ordering::SeqCst);
        self.notify_activation(signal);
        Ok(())
    }
    pub fn policy(&self) -> Option<&Policy> {
        self.policy.get().map(Arc::as_ref)
    }
    /// Original renderer only, after its exact expected-version terminal CAS.
    /// This observes policy, not native cleanup/join or automatic-start authority.
    pub(crate) fn publish_terminal_policy(&self, word: PolicyWord) {
        #[cfg(test)]
        self.terminal_policy_test_gate.pass();
        self.terminal_policy.store(word.0, Ordering::SeqCst);
    }
    pub fn observed_terminal_policy(&self) -> Option<PolicyWord> {
        let word = self.terminal_policy.load(Ordering::SeqCst);
        (word != 0).then_some(PolicyWord(word))
    }
    /// Original renderer, for a settings halt ending on the verified
    /// predecessor after the successor crossed its exact commitment.
    pub(crate) fn publish_settings_halt_policy(&self, word: PolicyWord) {
        self.settings_halt_policy.store(word.0, Ordering::Release);
    }
    pub(crate) fn observed_settings_halt_policy(&self) -> Option<PolicyWord> {
        let word = self.settings_halt_policy.load(Ordering::Acquire);
        (word != 0).then_some(PolicyWord(word))
    }
    pub(crate) fn publish_committed_source(&self, source: u64) {
        self.committed_source.store(source, Ordering::SeqCst);
    }
    pub(crate) fn committed_source(&self) -> u64 {
        self.committed_source.load(Ordering::SeqCst)
    }
    /// Original decoder only, after B production has stopped and actual native
    /// retirement succeeded. Source generations are unique within this task.
    pub(crate) fn request_discard(&self, source: u64) -> Result<(), Error> {
        if source == 0 || self.committed_source() == source {
            return Err(Error::Stale);
        }
        self.discard_request
            .compare_exchange(0, source, Ordering::SeqCst, Ordering::SeqCst)
            .map(|_| ())
            .map_err(|old| {
                if old == source {
                    Error::Invalid
                } else {
                    Error::Stale
                }
            })
    }
    pub(crate) fn requested_discard(&self) -> u64 {
        self.discard_request.load(Ordering::SeqCst)
    }
    /// Original serial owner only, after dropping the matching PreparedNext
    /// before provider acquisition. This is input cancellation, not native or
    /// provider retirement; no successor Identity is constructed.
    pub(crate) fn publish_unopened_discard(&self, source: u64) {
        self.discard_unopened.store(source, Ordering::SeqCst);
    }
    pub(crate) fn unopened_discarded(&self, source: u64) -> bool {
        self.discard_unopened.load(Ordering::SeqCst) == source
    }
    pub(crate) fn finish_unopened_discard(&self, source: u64) -> Result<(), Error> {
        if !self.unopened_discarded(source) || !self.processing_discarded(source) {
            return Err(Error::Stale);
        }
        self.discard_completed.store(source, Ordering::SeqCst);
        Ok(())
    }
    pub(crate) fn publish_native_discard(&self, source: u64) {
        self.discard_native.store(source, Ordering::SeqCst);
    }
    pub(crate) fn publish_render_discard(&self, source: u64) {
        self.discard_rendered.store(source, Ordering::SeqCst);
    }
    pub(crate) fn render_discarded(&self, source: u64) -> bool {
        self.discard_rendered.load(Ordering::SeqCst) == source
    }
    pub(crate) fn acknowledge_processing_discard(&self, source: u64) {
        self.discard_processing.store(source, Ordering::SeqCst);
    }
    pub(crate) fn native_discarded(&self, source: u64) -> bool {
        self.discard_native.load(Ordering::SeqCst) == source
    }
    pub(crate) fn processing_discarded(&self, source: u64) -> bool {
        self.discard_processing.load(Ordering::SeqCst) == source
    }
    pub(crate) fn discard_returns_complete(&self, source: u64) -> bool {
        self.discard_rendered.load(Ordering::SeqCst) == source
            && self.discard_processing.load(Ordering::SeqCst) == source
    }
    pub(crate) fn finish_discard(&self, source: u64) -> Result<(), Error> {
        self.discard_request
            .compare_exchange(source, 0, Ordering::SeqCst, Ordering::SeqCst)
            .map_err(|_| Error::Stale)?;
        self.discard_completed.store(source, Ordering::SeqCst);
        Ok(())
    }
    pub(crate) fn discarded(&self, source: u64) -> bool {
        self.discard_completed.load(Ordering::SeqCst) == source
    }
    pub(crate) fn publish_physical_finish(&self) {
        self.physical_finish.store(true, Ordering::SeqCst);
    }
    pub(crate) fn physical_finished(&self) -> bool {
        self.physical_finish.load(Ordering::SeqCst)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Revocation {
    Revoked,
    Irrevocable(Snapshot),
}
impl Gate {
    /// Before the matching durable Policy word is exposed. A physical drain
    /// remains physical, but terminal capture cannot interleave this publication.
    pub fn begin_policy_publication(&self) -> Result<PolicyPublication<'_>, Error> {
        let mut old = self.snapshot();
        loop {
            let state = match old.state() {
                State::Ineligible | State::Eligible => State::PolicyPublishing,
                State::PolicyDraining => State::DrainingPublishing,
                State::PolicyPublishing | State::DrainingPublishing => return Err(Error::Stale),
                _ => {
                    return Ok(PolicyPublication {
                        gate: self,
                        pending: false,
                    });
                }
            };
            let serial = old.authorization().checked_add(1).ok_or(Error::Exhausted)?;
            let next = match snapshot(serial, state) {
                Ok(next) => next,
                Err(error) => {
                    self.cancel();
                    return Err(error);
                }
            };
            match self.cas(old, next) {
                Ok(_) => {
                    return Ok(PolicyPublication {
                        gate: self,
                        pending: true,
                    });
                }
                Err(actual) => old = actual,
            }
        }
    }
    pub fn new(serial: u64) -> Result<Self, Error> {
        Ok(Self {
            word: AtomicU64::new(snapshot(serial, State::Ineligible)?.0),
        })
    }
    pub fn snapshot(&self) -> Snapshot {
        Snapshot(self.word.load(Ordering::SeqCst))
    }
    /// Original non-render policy/SQL owners share this monotonic invalidation.
    /// It allocates the next serial in the same CAS as revocation, so concurrent
    /// publications cannot accidentally authorize a newer descriptor unchecked.
    pub fn invalidate(&self) -> Result<Revocation, Error> {
        let mut old = self.snapshot();
        loop {
            if !matches!(
                old.state(),
                State::Ineligible
                    | State::Eligible
                    | State::PolicyPublishing
                    | State::DrainingPublishing
            ) {
                return Ok(Revocation::Irrevocable(old));
            }
            let serial = old.authorization().checked_add(1).ok_or(Error::Exhausted)?;
            let state = match old.state() {
                State::PolicyPublishing | State::DrainingPublishing => old.state(),
                _ => State::Ineligible,
            };
            let next = match snapshot(serial, state) {
                Ok(next) => next,
                Err(error) => {
                    // Capacity refusal must not leave the obsolete descriptor
                    // eligible after a durable policy/source publication.
                    self.cancel();
                    return Err(error);
                }
            };
            match self.cas(old, next) {
                Ok(_) => return Ok(Revocation::Revoked),
                Err(actual) => old = actual,
            }
        }
    }
    /// Original control owner only, after matching consumed B identity promotes
    /// the next logical boundary in this same physical task. The exact old
    /// committed version must survive frontend/SQL cancellation. Drain/closed/
    /// canceled states never reopen. Serial space remains task-wide monotonic.
    pub fn advance_boundary(&self, expected: Snapshot, next_serial: u64) -> Result<(), Error> {
        if expected.state() != State::Committed || next_serial <= expected.authorization() {
            return Err(Error::Stale);
        }
        let next = snapshot(next_serial, State::Ineligible)?;
        self.cas(expected, next)
            .map(|_| ())
            .map_err(|_| Error::Stale)
    }
    /// Control owner calls before new policy/authority success is exposed.
    /// Physical drain, positive commitment and terminal closure cannot reopen.
    pub fn revoke(&self, next_serial: u64) -> Result<Revocation, Error> {
        let next = snapshot(next_serial, State::Ineligible)?;
        let mut old = self.snapshot();
        loop {
            match old.state() {
                State::Committed
                | State::PolicyDraining
                | State::ClosedAtTerminal
                | State::Canceled
                | State::CommittedCanceled
                | State::DrainingCanceled => return Ok(Revocation::Irrevocable(old)),
                State::DrainingPublishing => return Ok(Revocation::Irrevocable(old)),
                State::Ineligible | State::Eligible | State::PolicyPublishing => (),
            }
            if next_serial <= old.authorization() {
                return Err(Error::Stale);
            }
            let next = if old.state() == State::PolicyPublishing {
                next.with(State::PolicyPublishing)
            } else {
                next
            };
            match self
                .word
                .compare_exchange(old.0, next.0, Ordering::SeqCst, Ordering::SeqCst)
            {
                Ok(_) => return Ok(Revocation::Revoked),
                Err(word) => old = Snapshot(word),
            }
        }
    }
    /// Only after the matching immutable descriptor is safely delivered.
    pub fn authorize(&self, serial: u64) -> Result<(), Snapshot> {
        let expected = snapshot(serial, State::Ineligible).map_err(|_| self.snapshot())?;
        self.cas(expected, expected.with(State::Eligible))
            .map(|_| ())
    }
    /// Renderer: immediately before the first B-specific shared state mutation.
    pub fn try_commit(&self, serial: u64) -> Result<Snapshot, Snapshot> {
        let expected = snapshot(serial, State::Eligible).map_err(|_| self.snapshot())?;
        self.cas(expected, expected.with(State::Committed))
    }
    /// Renderer caller must already prove exact verified/submitted A coverage.
    /// This is sticky physical terminal admission, not logical Queue Finish.
    pub fn try_policy_drain(&self, expected: Snapshot) -> Result<Snapshot, Snapshot> {
        if !matches!(
            expected.state(),
            State::Ineligible | State::Eligible | State::PolicyPublishing
        ) {
            return Err(self.snapshot());
        }
        self.cas(
            expected,
            expected.with(if expected.state() == State::PolicyPublishing {
                State::DrainingPublishing
            } else {
                State::PolicyDraining
            }),
        )
    }
    /// Capture expected -> load policy -> call this with THAT expected. A failed
    /// CAS discards the tentative policy receipt; never close a newer version.
    pub fn try_close_terminal(&self, expected: Snapshot) -> Result<Snapshot, Snapshot> {
        if !matches!(
            expected.state(),
            State::Ineligible | State::Eligible | State::PolicyDraining
        ) {
            return Err(self.snapshot());
        }
        self.cas(expected, expected.with(State::ClosedAtTerminal))
    }
    /// Frontend/control owner; later explicit native stop retains its own ACK.
    pub fn cancel(&self) -> Snapshot {
        let mut old = self.snapshot();
        loop {
            let next = match old.state() {
                State::Ineligible | State::Eligible | State::PolicyPublishing => State::Canceled,
                State::Committed => State::CommittedCanceled,
                State::PolicyDraining | State::DrainingPublishing => State::DrainingCanceled,
                State::Canceled
                | State::ClosedAtTerminal
                | State::CommittedCanceled
                | State::DrainingCanceled => return old,
            };
            match self.cas(old, old.with(next)) {
                Ok(next) => return next,
                Err(actual) => old = actual,
            }
        }
    }
    fn cas(&self, expected: Snapshot, next: Snapshot) -> Result<Snapshot, Snapshot> {
        self.word
            .compare_exchange(expected.0, next.0, Ordering::SeqCst, Ordering::SeqCst)
            .map(|_| next)
            .map_err(Snapshot)
    }
}

/// Full persisted revision stays separate from authorization identity. Ordinals
/// cover all acknowledged playback saves; a gate can retain a same-mode word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PolicyWord(u64);
impl PolicyWord {
    pub fn mode(self) -> u8 {
        (self.0 & 3) as u8
    }
    pub fn ordinal(self) -> u64 {
        self.0 >> 2
    }
}
pub struct Policy {
    base: u64,
    word: AtomicU64,
}
#[derive(Clone, Copy, Debug)]
pub struct Publication {
    expected: PolicyWord,
    next: PolicyWord,
}
impl Policy {
    pub fn new(saved_revision: u64, mode: u8) -> Result<Self, Error> {
        if saved_revision == 0 || mode > 2 {
            return Err(Error::Invalid);
        }
        Ok(Self {
            base: saved_revision,
            word: AtomicU64::new(4 | u64::from(mode)),
        })
    }
    pub fn load(&self) -> PolicyWord {
        PolicyWord(self.word.load(Ordering::SeqCst))
    }
    pub fn saved_revision(&self, word: PolicyWord) -> Result<u64, Error> {
        self.base
            .checked_add(word.ordinal().checked_sub(1).ok_or(Error::Invalid)?)
            .ok_or(Error::Exhausted)
    }
    /// Validate capacity before scheduling a settings replacement. A matching
    /// later Durable readback is idempotent and never invents another revision.
    pub fn prepare(&self, saved_revision: u64, mode: u8) -> Result<Publication, Error> {
        if mode > 2 {
            return Err(Error::Invalid);
        }
        let expected = self.load();
        let current = self.saved_revision(expected)?;
        if saved_revision == current && mode == expected.mode() {
            return Ok(Publication {
                expected,
                next: expected,
            });
        }
        if current.checked_add(1).ok_or(Error::Exhausted)? != saved_revision {
            return Err(Error::Stale);
        }
        let ordinal = expected.ordinal().checked_add(1).ok_or(Error::Exhausted)?;
        if ordinal > u64::MAX >> 2 {
            return Err(Error::Exhausted);
        }
        Ok(Publication {
            expected,
            next: PolicyWord((ordinal << 2) | u64::from(mode)),
        })
    }
    /// Sole non-render policy owner, after exact Durable original acknowledgment
    /// and gate revocation/next-boundary disposition. Output only loads.
    pub fn publish(&self, publication: Publication) -> Result<PolicyWord, Error> {
        self.word
            .compare_exchange(
                publication.expected.0,
                publication.next.0,
                Ordering::SeqCst,
                Ordering::SeqCst,
            )
            .map(|_| publication.next)
            .map_err(|_| Error::Stale)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn original_task_is_inert_until_registered_activation_and_cancellation_cannot_reopen() {
        let session = Session::new().unwrap();
        let policy = Arc::new(Policy::new(99, 1).unwrap());
        assert!(!session.enabled());
        assert!(session.policy().is_none());
        session.activate(policy.clone()).unwrap();
        session.activate(policy).unwrap();
        assert!(session.enabled());
        assert_eq!(session.policy().unwrap().load().mode(), 1);
        assert!(
            session
                .activate(Arc::new(Policy::new(99, 1).unwrap()))
                .is_err()
        );
        session.gate.authorize(1).unwrap();
        let committed = session.gate.try_commit(1).unwrap();
        session.gate.advance_boundary(committed, 2).unwrap();
        session.gate.authorize(2).unwrap();
        let second = session.gate.try_commit(2).unwrap();
        session.gate.cancel();
        assert!(session.gate.advance_boundary(second, 3).is_err());
        let canceled = Session::new().unwrap();
        canceled.gate.cancel();
        assert!(
            canceled
                .activate(Arc::new(Policy::new(1, 0).unwrap()))
                .is_err()
        );
        assert!(!canceled.enabled());
    }
    #[test]
    fn one_cutoff_orders_invalidation_commit_and_control() {
        let gate = Gate::new(1).unwrap();
        gate.authorize(1).unwrap();
        assert_eq!(gate.revoke(2), Ok(Revocation::Revoked));
        assert!(gate.try_commit(1).is_err());
        gate.authorize(2).unwrap();
        let committed = gate.try_commit(2).unwrap();
        assert_eq!(committed.state(), State::Committed);
        assert_eq!(gate.revoke(3), Ok(Revocation::Irrevocable(committed)));
        assert!(gate.cancel().committed());
        assert!(gate.try_commit(2).is_err());
        let canceled = Gate::new(4).unwrap();
        canceled.authorize(4).unwrap();
        canceled.cancel();
        assert!(canceled.try_commit(4).is_err());
        assert!(canceled.authorize(4).is_err());
    }
    #[test]
    fn physical_drain_survives_late_descriptor_and_logical_policy_changes() {
        let gate = Gate::new(1).unwrap();
        let old = gate.snapshot();
        let draining = gate.try_policy_drain(old).unwrap();
        assert_eq!(draining.state(), State::PolicyDraining);
        assert!(gate.authorize(1).is_err());
        assert!(gate.try_commit(1).is_err());
        assert_eq!(gate.revoke(2), Ok(Revocation::Irrevocable(draining)));
        let policy = Policy::new(40, 0).unwrap();
        let next = policy.prepare(41, 1).unwrap();
        policy.publish(next).unwrap();
        assert_eq!(policy.load().mode(), 1);
        assert_eq!(gate.snapshot(), draining);
        assert_eq!(
            gate.try_close_terminal(draining).unwrap().state(),
            State::ClosedAtTerminal
        );
        assert!(gate.authorize(2).is_err());
    }
    #[test]
    fn terminal_snapshot_does_not_close_newer_version_with_old_policy() {
        let gate = Gate::new(1).unwrap();
        let policy = Policy::new(7, 0).unwrap();
        let expected = gate.snapshot();
        let old_policy = policy.load();
        gate.revoke(2).unwrap();
        policy.publish(policy.prepare(8, 1).unwrap()).unwrap();
        assert!(gate.try_close_terminal(expected).is_err());
        assert_eq!(old_policy.mode(), 0);
        let expected = gate.snapshot();
        let selected = policy.load();
        gate.try_close_terminal(expected).unwrap();
        policy.publish(policy.prepare(9, 2).unwrap()).unwrap();
        assert_eq!(selected.mode(), 1);
        assert_eq!(policy.load().mode(), 2);
        assert!(matches!(gate.revoke(3), Ok(Revocation::Irrevocable(_))));
        let stopped = Gate::new(1).unwrap();
        let expected = stopped.try_policy_drain(stopped.snapshot()).unwrap();
        assert!(stopped.cancel().policy_draining());
        assert!(
            stopped.try_close_terminal(expected).is_err(),
            "Stop changes the exact gate version"
        );
        assert!(stopped.authorize(1).is_err());
    }
    #[test]
    fn maximum_persisted_base_is_valid_and_duplicate_readback_idempotent() {
        let policy = Policy::new(u64::MAX, 2).unwrap();
        assert_eq!(policy.saved_revision(policy.load()), Ok(u64::MAX));
        let same = policy.prepare(u64::MAX, 2).unwrap();
        policy.publish(same).unwrap();
        assert_eq!(policy.load().ordinal(), 1);
        assert!(matches!(policy.prepare(0, 0), Err(Error::Exhausted)));
        let p = Policy::new(1, 0).unwrap();
        let saved = p.prepare(2, 1).unwrap();
        p.publish(saved).unwrap();
        assert!(p.publish(saved).is_err());
        p.publish(p.prepare(2, 1).unwrap()).unwrap();
        assert_eq!(p.load().ordinal(), 2);
        assert!(matches!(p.prepare(4, 1), Err(Error::Stale)));
        assert!(matches!(
            Gate::new(MAX_AUTHORIZATION + 1),
            Err(Error::Exhausted)
        ));
    }
    #[test]
    fn exhausted_authorization_cancels_old_eligibility_without_serial_reuse() {
        let gate = Gate::new(MAX_AUTHORIZATION).unwrap();
        gate.authorize(MAX_AUTHORIZATION).unwrap();
        assert_eq!(gate.invalidate(), Err(Error::Exhausted));
        assert_eq!(gate.snapshot().authorization(), MAX_AUTHORIZATION);
        assert_eq!(gate.snapshot().state(), State::Canceled);
        assert!(gate.try_commit(MAX_AUTHORIZATION).is_err());
        assert!(gate.authorize(MAX_AUTHORIZATION).is_err());
    }
    #[test]
    fn terminal_capture_cannot_close_between_invalidation_and_durable_word_publication() {
        for draining in [false, true] {
            let gate = Gate::new(1).unwrap();
            let policy = Policy::new(70, 0).unwrap();
            if draining {
                gate.try_policy_drain(gate.snapshot()).unwrap();
            }
            let before = gate.snapshot();
            let publication = gate.begin_policy_publication().unwrap();
            let middle = gate.snapshot();
            assert_eq!(middle.policy_draining(), draining);
            let old_mode = policy.load();
            assert_eq!(old_mode.mode(), 0);
            policy.publish(policy.prepare(71, 1).unwrap()).unwrap();
            assert!(gate.try_close_terminal(before).is_err());
            assert!(
                gate.try_close_terminal(middle).is_err(),
                "old load cannot close a publishing serial after the new durable word wins"
            );
            assert!(gate.try_commit(middle.authorization()).is_err());
            // A matching SQL mutation can revoke another serial while mode
            // publication owns the same transient physical/logical disposition.
            gate.invalidate().unwrap();
            assert_eq!(gate.snapshot().policy_draining(), draining);
            publication.finish().unwrap();
            let complete = gate.snapshot();
            assert_eq!(
                complete.state(),
                if draining {
                    State::PolicyDraining
                } else {
                    State::Ineligible
                }
            );
            assert_eq!(policy.load().mode(), 1);
            gate.try_close_terminal(complete).unwrap();
        }
        let gate = Gate::new(1).unwrap();
        let publication = gate.begin_policy_publication().unwrap();
        gate.cancel();
        publication.finish().unwrap();
        assert_eq!(gate.snapshot().state(), State::Canceled);
        let abandoned = Gate::new(1).unwrap();
        drop(abandoned.begin_policy_publication().unwrap());
        assert_eq!(abandoned.snapshot().state(), State::Canceled);
    }
    #[test]
    fn positive_and_drain_race_have_one_irreversible_winner() {
        use std::sync::{Arc, Barrier};
        for _ in 0..32 {
            let gate = Arc::new(Gate::new(1).unwrap());
            gate.authorize(1).unwrap();
            let expected = gate.snapshot();
            let barrier = Arc::new(Barrier::new(2));
            let g = gate.clone();
            let b = barrier.clone();
            let writer = std::thread::spawn(move || {
                b.wait();
                g.try_commit(1).is_ok()
            });
            barrier.wait();
            let drain = gate.try_policy_drain(expected).is_ok();
            let commit = writer.join().unwrap();
            assert_ne!(drain, commit);
            assert!(matches!(
                gate.snapshot().state(),
                State::Committed | State::PolicyDraining
            ));
        }
    }
}
