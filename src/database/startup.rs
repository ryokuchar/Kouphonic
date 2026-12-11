//! One startup cancellation owner spans recovery, admission and migration.
use super::*;
use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};

#[cfg(test)]
type PhaseHook = Box<dyn Fn(&str) + Send>;
pub(crate) struct StartupControl {
    pub(crate) cancelled: Arc<AtomicBool>,
    interrupt: Mutex<Option<rusqlite::InterruptHandle>>,
    cleanup: AtomicBool,
    callbacks: AtomicUsize,
    #[cfg(test)]
    pub(super) hook: Mutex<Option<PhaseHook>>,
}

#[cfg(test)]
#[path = "../../dev/tests/database_startup_budget.rs"]
mod budget_tests;
impl StartupControl {
    pub(crate) fn new(cancelled: Arc<AtomicBool>) -> Arc<Self> {
        Arc::new(Self {
            cancelled,
            interrupt: Mutex::new(None),
            cleanup: AtomicBool::new(false),
            callbacks: AtomicUsize::new(0),
            #[cfg(test)]
            hook: Mutex::new(None),
        })
    }
    pub(crate) fn check(&self) -> Result<(), LibraryError> {
        if self.cleanup.load(Ordering::Acquire) {
            Ok(())
        } else if self.cancelled.load(Ordering::Acquire) {
            Err(LibraryError::Closed)
        } else if self.callbacks.load(Ordering::Relaxed) >= MAX_STARTUP_PROGRESS_CALLBACKS {
            Err(LibraryError::ValidationLimit)
        } else {
            Ok(())
        }
    }
    pub(crate) fn interrupt(&self) {
        let guard = self.interrupt.lock().unwrap_or_else(|e| e.into_inner());
        if self.check().is_err()
            && let Some(handle) = guard.as_ref()
        {
            handle.interrupt();
        }
    }
    pub(super) fn install(self: &Arc<Self>, c: &Connection) {
        *self.interrupt.lock().unwrap_or_else(|e| e.into_inner()) = Some(c.get_interrupt_handle());
        let cancel = self.clone();
        c.progress_handler(
            1000,
            Some(move || cancel.progress("startup-progress").is_err()),
        );
    }
    // Specialized SQL observers must charge this same owner so recovery,
    // integrity and subsequent admission share one cumulative work budget.
    pub(super) fn progress(&self, phase: &str) -> Result<(), LibraryError> {
        if !self.cleanup.load(Ordering::Acquire) {
            self.callbacks.fetch_add(1, Ordering::Relaxed);
        }
        self.phase(phase)
    }
    pub(super) fn clear(&self) {
        self.interrupt
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
    }
    pub(crate) fn phase(&self, _name: &str) -> Result<(), LibraryError> {
        #[cfg(test)]
        if let Some(hook) = self.hook.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            hook(_name);
        }
        self.check()
    }
    pub(super) fn begin_cleanup(&self) {
        let _guard = self.interrupt.lock().unwrap_or_else(|e| e.into_inner());
        self.cleanup.store(true, Ordering::Release);
    }
    pub(super) fn end_cleanup(&self) {
        self.cleanup.store(false, Ordering::Release);
    }
}
