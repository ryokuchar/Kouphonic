//! Per-instance scheduling barriers, compiled only in the test harness.
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Debug, Default)]
pub(crate) struct Gate {
    held: AtomicBool,
    pub(crate) reached: AtomicBool,
}
pub(crate) struct Hold(Arc<Gate>);
impl Gate {
    pub(crate) fn arm(self: &Arc<Self>) -> Hold {
        self.reached.store(false, Ordering::Release);
        self.held.store(true, Ordering::Release);
        Hold(self.clone())
    }
    pub(crate) fn pass(&self) {
        if self.held.load(Ordering::Acquire) {
            self.reached.store(true, Ordering::Release);
            while self.held.load(Ordering::Acquire) {
                std::thread::yield_now();
            }
        }
    }
}
impl Drop for Hold {
    fn drop(&mut self) {
        self.0.held.store(false, Ordering::Release);
    }
}
