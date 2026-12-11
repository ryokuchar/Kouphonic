//! GPL-3.0-only. cfg(test) observation only; no transport or DSP authority.
//! One producer, concurrent readers. Published slots never change or wrap.
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::Instant;
pub const FIELDS: usize = 12;
pub const CAPACITY: usize = 32768;
struct Slot {
    committed: AtomicBool,
    values: [AtomicU64; FIELDS],
}
pub struct EventLog {
    began: Instant,
    reserved: AtomicUsize,
    overflow: AtomicBool,
    slots: Box<[Slot]>,
}
impl EventLog {
    pub fn new(capacity: usize) -> Self {
        Self::new_at(capacity, Instant::now())
    }
    pub fn new_at(capacity: usize, began: Instant) -> Self {
        assert!(capacity > 0 && capacity <= CAPACITY);
        Self {
            began,
            reserved: AtomicUsize::new(0),
            overflow: AtomicBool::new(false),
            slots: (0..capacity)
                .map(|_| Slot {
                    committed: AtomicBool::new(false),
                    values: std::array::from_fn(|_| AtomicU64::new(0)),
                })
                .collect(),
        }
    }
    pub fn record(&self, mut fields: [u64; FIELDS]) {
        let i = self.reserved.fetch_add(1, Ordering::Relaxed);
        let Some(slot) = self.slots.get(i) else {
            self.overflow.store(true, Ordering::Release);
            return;
        };
        fields[0] = self.began.elapsed().as_nanos().min(u128::from(u64::MAX)) as u64;
        for (to, from) in slot.values.iter().zip(fields) {
            to.store(from, Ordering::Relaxed);
        }
        slot.committed.store(true, Ordering::Release);
    }
    /// A live reader returns only a fully committed immutable prefix. Setup,
    /// JSON/snapshot allocations and reads are outside real-time observations.
    pub fn snapshot(&self) -> Vec<[u64; FIELDS]> {
        self.slots
            .iter()
            .take_while(|s| s.committed.load(Ordering::Acquire))
            .map(|s| std::array::from_fn(|i| s.values[i].load(Ordering::Relaxed)))
            .collect()
    }
    pub fn overflowed(&self) -> bool {
        self.overflow.load(Ordering::Acquire)
    }
    pub fn capacity(&self) -> usize {
        self.slots.len()
    }
    pub fn requested_slot_bytes(&self) -> usize {
        self.slots.len() * std::mem::size_of::<Slot>()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn diagnostic_eventlog_committed_prefix_overflow_and_no_rewrite() {
        let p = EventLog::new(2);
        p.record([9, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]);
        let first = p.snapshot();
        assert_eq!(first.len(), 1);
        assert_eq!(first[0][1..], [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]);
        p.record([0; FIELDS]);
        p.record([99; FIELDS]);
        assert!(p.overflowed());
        assert_eq!(p.snapshot()[0], first[0]);
        assert_eq!(p.snapshot().len(), 2);
    }
    #[test]
    fn diagnostic_eventlog_record_has_zero_rust_requests() {
        let p = EventLog::new(4);
        crate::performance_support::begin_interval();
        for _ in 0..4 {
            p.record([0; FIELDS]);
        }
        let (calls, bytes) = crate::performance_support::end_interval();
        assert_eq!((calls, bytes), (0, 0));
        assert_eq!(p.snapshot().len(), 4);
    }
}
