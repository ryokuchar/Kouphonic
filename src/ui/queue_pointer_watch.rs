//! GPL-3.0-only. Latch context invalidation even when A -> B -> A precedes a frame.
//! Pinned Slint 1.18.1 property tracking is used without timers or unsafe code.
use slint::{Model, ModelRc, private_unstable_api::re_exports::PropertyTracker};
use std::pin::Pin;

pub struct QueuePointerWatch {
    tracker: Pin<Box<PropertyTracker>>,
}
impl Default for QueuePointerWatch {
    fn default() -> Self {
        Self::new()
    }
}
impl QueuePointerWatch {
    pub fn new() -> Self {
        Self {
            tracker: Box::pin(PropertyTracker::default()),
        }
    }
    /// Read the actual generated projection properties in these closures. Copied
    /// snapshots cannot register dependencies. At most 17 catalog rows are watched.
    pub fn arm<T: Clone + 'static>(
        &self,
        catalog: impl FnOnce() -> ModelRc<T>,
        context: impl FnOnce(),
    ) -> bool {
        self.tracker.as_ref().evaluate_as_dependency_root(|| {
            context();
            let model = catalog();
            let count = model.row_count();
            if count > super::queue_presentation::MAX_CHOICES {
                return false;
            }
            model.model_tracker().track_row_count_changes();
            for index in 0..count {
                model.model_tracker().track_row_data_changes(index);
            }
            true
        })
    }
    /// A dirty tracker stays dirty until the next explicit press arms it again.
    /// Returning to the captured values cannot revive the earlier gesture.
    pub fn valid(&self) -> bool {
        !self.tracker.as_ref().is_dirty()
    }
}
