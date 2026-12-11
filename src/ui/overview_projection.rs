//! GPL-3.0-only. Shared bounded overview publication. Typed adapters validate currency and own
//! their distinct leases; this owner decides reuse, replacement and notifications.
use slint::{Model, ModelNotify, ModelRc};
use std::{cell::RefCell, rc::Rc};

pub(crate) trait OverviewRow: Clone + PartialEq + 'static {
    fn same_identity(&self, other: &Self) -> bool;
}

pub(crate) struct OverviewModel<R: OverviewRow, L: 'static> {
    rows: RefCell<Vec<R>>,
    // A refreshed model can retain its identity while replacing its current
    // admission lease. Copies held by old replies remain separately charged.
    lease: RefCell<L>,
    notify: ModelNotify,
}
impl<R: OverviewRow, L: 'static> Model for OverviewModel<R, L> {
    type Data = R;
    fn row_count(&self) -> usize {
        self.rows.borrow().len()
    }
    fn row_data(&self, row: usize) -> Option<R> {
        self.rows.borrow().get(row).cloned()
    }
    fn model_tracker(&self) -> &dyn slint::ModelTracker {
        &self.notify
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}
impl<R: OverviewRow, L: 'static> OverviewModel<R, L> {
    /// The caller has admitted <=128 rows and revoked old action proofs before
    /// invoking this. Only an equal ordered identity sequence permits reuse.
    /// Return the replaced owner for the adapter's real retirement handoff.
    pub(crate) fn publish(
        current: &ModelRc<R>,
        rows: Vec<R>,
        lease: L,
    ) -> (ModelRc<R>, Option<ModelRc<R>>) {
        assert!(rows.len() <= 128, "Unadmitted overview page");
        if let Some(model) = current.as_any().downcast_ref::<Self>() {
            let compatible = {
                let old = model.rows.borrow();
                old.len() == rows.len() && old.iter().zip(&rows).all(|(a, b)| a.same_identity(b))
            };
            if compatible {
                // Install the new charge before releasing the old owner.
                *model.lease.borrow_mut() = lease;
                let row_count = rows.len();
                let mut changed = [false; 128];
                {
                    let mut old = model.rows.borrow_mut();
                    for (index, row) in rows.into_iter().enumerate() {
                        if old[index] != row {
                            old[index] = row;
                            changed[index] = true;
                        }
                    }
                }
                // Observers can inspect any row during a notification. Publish
                // the complete successor first, with no borrow or row clones
                // carried into callbacks; unchanged delegates remain silent.
                for (index, changed) in changed.into_iter().take(row_count).enumerate() {
                    if changed {
                        model.notify.row_changed(index);
                    }
                }
                return (current.clone(), None);
            }
        }
        let model = ModelRc::from(Rc::new(Self {
            rows: RefCell::new(rows),
            lease: RefCell::new(lease),
            notify: ModelNotify::default(),
        }));
        (model, (current.row_count() > 0).then(|| current.clone()))
    }
    pub(crate) fn update(&self, index: usize, update: impl FnOnce(&mut R)) {
        let changed = {
            let mut rows = self.rows.borrow_mut();
            let Some(row) = rows.get_mut(index) else {
                return;
            };
            let before = row.clone();
            update(row);
            *row != before
        };
        if changed {
            self.notify.row_changed(index);
        }
    }
}

#[cfg(test)]
#[path = "../../dev/tests/overview_model_publication.rs"]
mod publication_tests;
