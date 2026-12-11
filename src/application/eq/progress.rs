//! One compiler progress subscription. Sequence is changed by original owners;
//! registering a waiter never grants capacity and never retries numerical work.
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

#[derive(Default)]
pub(super) struct Progress {
    sequence: AtomicU64,
    subscribed: AtomicBool,
    exhausted: AtomicBool,
}
impl Progress {
    pub(super) fn snapshot(&self) -> u64 {
        self.sequence.load(Ordering::SeqCst)
    }
    pub(super) fn subscribe(&self, observed: u64) -> bool {
        // Both parties publish then inspect a different atomic. Sequential
        // consistency forbids registration and completion both observing the
        // other's old value (and therefore both deciding no wake is needed).
        self.subscribed.store(true, Ordering::SeqCst);
        // Recheck closes completion-before/during-registration.
        self.snapshot() != observed || self.exhausted.load(Ordering::SeqCst)
    }
    pub(super) fn unsubscribe(&self) {
        self.subscribed.store(false, Ordering::SeqCst);
    }
    pub(super) fn advance(&self) -> bool {
        if self
            .sequence
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_add(1))
            .is_err()
        {
            self.exhausted.store(true, Ordering::SeqCst);
        }
        self.subscribed.load(Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Barrier};
    #[test]
    fn completion_before_registration_remains_level_visible() {
        let p = Progress::default();
        let seen = p.snapshot();
        assert!(!p.advance());
        assert!(p.subscribe(seen));
        let current = p.snapshot();
        assert!(!p.subscribe(current));
        assert!(p.advance());
        assert!(p.subscribe(current));
    }
    #[test]
    fn registration_before_completion_subscribes_original_producer() {
        let p = Arc::new(Progress::default());
        let barrier = Arc::new(Barrier::new(2));
        let worker = p.clone();
        let b = barrier.clone();
        let t = std::thread::spawn(move || {
            b.wait();
            assert!(worker.advance());
        });
        let seen = p.snapshot();
        assert!(!p.subscribe(seen));
        barrier.wait();
        t.join().unwrap();
        assert!(p.subscribe(seen));
        p.unsubscribe();
        assert!(!p.advance());
    }
    #[test]
    fn concurrent_registration_and_completion_cannot_both_miss_the_wake() {
        let p = Arc::new(Progress::default());
        let barrier = Arc::new(Barrier::new(2));
        let notified = Arc::new(AtomicBool::new(false));
        let worker = p.clone();
        let b = barrier.clone();
        let n = notified.clone();
        let thread = std::thread::spawn(move || {
            for _ in 0..1024 {
                b.wait();
                n.store(worker.advance(), Ordering::SeqCst);
                b.wait();
            }
        });
        for _ in 0..1024 {
            p.unsubscribe();
            let observed = p.snapshot();
            barrier.wait();
            let changed = p.subscribe(observed);
            barrier.wait();
            assert!(changed || notified.load(Ordering::SeqCst));
        }
        thread.join().unwrap();
    }
    #[test]
    fn sequence_exhaustion_is_sticky_and_does_not_wrap() {
        let p = Progress {
            sequence: AtomicU64::new(u64::MAX),
            ..Progress::default()
        };
        p.advance();
        assert_eq!(p.snapshot(), u64::MAX);
        assert!(p.subscribe(u64::MAX));
    }
}
