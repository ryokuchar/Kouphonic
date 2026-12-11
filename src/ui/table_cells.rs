//! Sparse, stamped decorations for at most 256 realized rows. This model's
//! logical count may cover the library; only visible rows own images/check state.
use kouphonic::query::TrackId;
use slint::{Model, ModelNotify};
use std::cell::{Cell, RefCell};

struct Slot<T> {
    index: usize,
    track: TrackId,
    value: T,
}
pub struct TableCells<T: Clone + Default + 'static> {
    stamp: Cell<u64>,
    count: Cell<usize>,
    slots: RefCell<Vec<Slot<T>>>,
    notify: ModelNotify,
}
impl<T: Clone + Default + 'static> Default for TableCells<T> {
    fn default() -> Self {
        Self {
            stamp: Cell::new(0),
            count: Cell::new(0),
            slots: RefCell::default(),
            notify: ModelNotify::default(),
        }
    }
}
impl<T: Clone + Default + 'static> TableCells<T> {
    /// Complete validation precedes mutation; callers pass live stable identities
    /// from ContinuousModel::visible_identities, never display strings as IDs.
    pub fn replace(
        &self,
        count: usize,
        stamp: u64,
        visible: &[(usize, TrackId)],
    ) -> Result<(), &'static str> {
        self.reconcile(count, stamp, visible, false)
    }
    /// The binding has checked unchanged scope/content/order. Action stamps may
    /// advance independently while intersection pixels retain their real owners.
    pub fn reconcile(
        &self,
        count: usize,
        stamp: u64,
        visible: &[(usize, TrackId)],
        compatible: bool,
    ) -> Result<(), &'static str> {
        if count > i32::MAX as usize
            || visible.len() > 256
            || visible.iter().enumerate().any(|(i, (index, id))| {
                *index >= count || visible[..i].iter().any(|(n, t)| n == index || t == id)
            })
        {
            return Err("Invalid visible song cells");
        }
        let mut old = self.slots.borrow_mut();
        let same_scope = compatible || self.stamp.get() == stamp;
        let reset = self.count.get() != count || !same_scope;
        let mut changed = old
            .iter()
            .filter(|s| !visible.iter().any(|(i, t)| *i == s.index && *t == s.track))
            .map(|s| s.index)
            .collect::<Vec<_>>();
        let mut slots = Vec::with_capacity(visible.len());
        for (index, track) in visible {
            if !old.iter().any(|s| s.index == *index && s.track == *track) {
                changed.push(*index);
            }
            let value = if same_scope {
                old.iter()
                    .position(|s| s.index == *index && s.track == *track)
                    .map(|i| std::mem::take(&mut old[i].value))
                    .unwrap_or_default()
            } else {
                T::default()
            };
            slots.push(Slot {
                index: *index,
                track: *track,
                value,
            });
        }
        *old = slots;
        drop(old);
        self.count.set(count);
        self.stamp.set(stamp);
        if reset {
            self.notify.reset();
        } else {
            // Keep delegates for the intersection. Leaving indices must also
            // observe their empty decoration after sparse ownership is dropped.
            changed.sort_unstable();
            changed.dedup();
            for index in changed {
                self.notify.row_changed(index);
            }
        }
        Ok(())
    }
    pub fn publish_if_changed(&self, stamp: u64, index: usize, track: TrackId, value: T) -> bool
    where
        T: PartialEq,
    {
        if self.stamp.get() != stamp {
            return false;
        }
        if self
            .slots
            .borrow()
            .iter()
            .any(|s| s.index == index && s.track == track && s.value == value)
        {
            return true;
        }
        self.publish(stamp, index, track, value)
    }
    pub fn publish(&self, stamp: u64, index: usize, track: TrackId, value: T) -> bool {
        if self.stamp.get() != stamp {
            return false;
        }
        let mut slots = self.slots.borrow_mut();
        let Some(slot) = slots
            .iter_mut()
            .find(|s| s.index == index && s.track == track)
        else {
            return false;
        };
        slot.value = value;
        drop(slots);
        self.notify.row_changed(index);
        true
    }
    pub fn retire(&self) {
        self.slots.borrow_mut().clear();
        self.notify.reset();
    }
}
impl<T: Clone + Default + 'static> Model for TableCells<T> {
    type Data = T;
    fn row_count(&self) -> usize {
        self.count.get()
    }
    fn row_data(&self, index: usize) -> Option<T> {
        (index < self.count.get()).then(|| {
            self.slots
                .borrow()
                .iter()
                .find(|s| s.index == index)
                .map(|s| s.value.clone())
                .unwrap_or_default()
        })
    }
    fn model_tracker(&self) -> &dyn slint::ModelTracker {
        &self.notify
    }
}
