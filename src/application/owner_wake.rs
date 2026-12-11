//! One original Application owner: sticky thread token plus a work predicate.
//! Render signaling takes no application mutex, allocates nothing and never
//! upgrades/drops a Shared owner. The owning wait retains actual thread identity.
use std::{
    sync::{
        Arc, Condvar, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, Thread},
    time::Duration,
};

pub(super) struct OwnerWake {
    pending: Arc<AtomicBool>,
    owner: OnceLock<Thread>,
    registered: AtomicBool,
    // Retained for existing guarded producer/test API. Production owner parking
    // is token-based, so render never depends on Condvar's check/wait interval.
    compatibility: Condvar,
}
pub(super) const HEAP_RESERVATION: usize = std::mem::size_of::<OwnerWake>()
    + 64
    + std::mem::size_of::<AtomicBool>()
    + 64
    + std::mem::size_of::<Arc<OwnerWake>>()
    + 64; // One cached callback allocation.
impl OwnerWake {
    pub(super) fn new(pending: Arc<AtomicBool>) -> Self {
        Self {
            pending,
            owner: OnceLock::new(),
            registered: AtomicBool::new(false),
            compatibility: Condvar::new(),
        }
    }
    /// Register before checking predicates. A signal before registration remains
    /// in pending; a signal after registration leaves a sticky unpark token.
    pub(super) fn bind_current(&self) {
        let owner = self.owner.get_or_init(thread::current);
        assert_eq!(
            owner.id(),
            thread::current().id(),
            "Application wait owner changed"
        );
        // Registration and notification each publish then inspect the other
        // predicate. A single SC order prevents both from observing old state.
        self.registered.store(true, Ordering::SeqCst);
    }
    pub(super) fn notify_owner(&self) {
        self.pending.store(true, Ordering::SeqCst);
        if self.registered.load(Ordering::SeqCst) {
            self.owner
                .get()
                .expect("registered original owner")
                .unpark();
        }
    }
    pub(super) fn take_pending(&self) -> bool {
        self.pending.swap(false, Ordering::SeqCst)
    }
    pub(super) fn notify_one(&self) {
        self.notify_owner();
        self.compatibility.notify_one();
    }
    pub(super) fn park(&self, timeout: Duration) {
        self.bind_current();
        // Another blocking primitive on this original thread may consume its
        // unpark token. The retained level predicate remains authoritative.
        // A later signal still leaves a sticky token across this final check.
        if !self.pending.load(Ordering::SeqCst) {
            thread::park_timeout(timeout);
        }
    }
    // Existing bounded shutdown drains use the guarded Condvar interface.
    // Normal Application work and renderer progress use the sticky owner token.
    pub(super) fn wait_timeout<'a, T>(
        &self,
        guard: std::sync::MutexGuard<'a, T>,
        timeout: Duration,
    ) -> std::sync::LockResult<(std::sync::MutexGuard<'a, T>, std::sync::WaitTimeoutResult)> {
        self.compatibility.wait_timeout(guard, timeout)
    }
    #[cfg(test)]
    pub(super) fn wait_timeout_while<'a, T, F>(
        &self,
        guard: std::sync::MutexGuard<'a, T>,
        timeout: Duration,
        condition: F,
    ) -> std::sync::LockResult<(std::sync::MutexGuard<'a, T>, std::sync::WaitTimeoutResult)>
    where
        F: FnMut(&mut T) -> bool,
    {
        self.compatibility
            .wait_timeout_while(guard, timeout, condition)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    #[test]
    fn pending_work_survives_an_intervening_consumer_of_the_thread_token() {
        let wake = Arc::new(OwnerWake::new(Arc::new(AtomicBool::new(false))));
        let original = wake.clone();
        let (ready_send, ready) = mpsc::sync_channel(1);
        let (continue_send, continuation) = mpsc::sync_channel(1);
        let (done_send, done) = mpsc::sync_channel(1);
        let owner = thread::spawn(move || {
            original.bind_current();
            ready_send.send(()).unwrap();
            continuation.recv().unwrap();
            thread::park_timeout(Duration::ZERO);
            original.park(Duration::from_secs(30));
            done_send.send(()).unwrap();
        });
        ready.recv_timeout(Duration::from_secs(5)).unwrap();
        wake.notify_owner();
        continue_send.send(()).unwrap();
        let completed = done.recv_timeout(Duration::from_secs(5));
        if completed.is_err() {
            wake.notify_owner();
        }
        owner.join().unwrap();
        assert!(completed.is_ok(), "retained pending predicate was ignored");
    }
    #[test]
    fn first_owner_registration_racing_with_notification_cannot_lose_work() {
        use std::sync::Barrier;
        let start = Arc::new(Barrier::new(2));
        let owner_start = start.clone();
        let (send, receive) = mpsc::sync_channel::<Arc<OwnerWake>>(1);
        let (done, finished) = mpsc::sync_channel(1);
        let owner = thread::spawn(move || {
            while let Ok(wake) = receive.recv() {
                // Consume only a previous round's token before the new race.
                thread::park_timeout(Duration::ZERO);
                owner_start.wait();
                wake.bind_current();
                if !wake.take_pending() {
                    wake.park(Duration::from_secs(30));
                }
                done.send(()).unwrap();
            }
        });
        let mut missed = None;
        for round in 0..1024 {
            let wake = Arc::new(OwnerWake::new(Arc::new(AtomicBool::new(false))));
            send.send(wake.clone()).unwrap();
            start.wait();
            wake.notify_owner();
            if finished.recv_timeout(Duration::from_secs(5)).is_err() {
                missed = Some(round);
                wake.notify_owner(); // Retire the watchdog failure without stranding the owner.
                break;
            }
        }
        drop(send);
        owner.join().unwrap();
        assert!(
            missed.is_none(),
            "first registration lost pending work at round {missed:?}"
        );
    }
}
