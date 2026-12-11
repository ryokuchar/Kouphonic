//! Keep one bounded Slint repeater model attached across cue/style updates.
use super::presentation::MAX_WINDOW_ROWS;
use slint::{Model, ModelRc, VecModel};
use std::rc::Rc;

pub struct ResidentRows<T: Clone + PartialEq + 'static> {
    rows: Rc<VecModel<T>>,
    capacity: usize,
}
impl<T: Clone + PartialEq + 'static> Default for ResidentRows<T> {
    fn default() -> Self {
        let rows = Vec::with_capacity(MAX_WINDOW_ROWS);
        let capacity = rows.capacity();
        Self {
            rows: Rc::new(VecModel::from(rows)),
            capacity,
        }
    }
}
impl<T: Clone + PartialEq + 'static> ResidentRows<T> {
    pub fn model(&self) -> ModelRc<T> {
        ModelRc::from(self.rows.clone())
    }
    /// The caller charges text/token/model/retiring capacities before this update.
    /// Existing delegates stay resident; changed row tokens retire their gestures.
    pub fn update(&self, rows: Vec<T>) -> bool {
        if rows.len() > MAX_WINDOW_ROWS {
            return false;
        }
        let old = self.rows.row_count();
        let new = rows.len();
        for (index, row) in rows.into_iter().enumerate() {
            if index >= old {
                self.rows.push(row);
            } else if self.rows.row_data(index).as_ref() != Some(&row) {
                self.rows.set_row_data(index, row);
            }
        }
        for index in (new..old).rev() {
            self.rows.remove(index);
        }
        true
    }
    pub fn inline_capacity_bytes(&self) -> usize {
        self.capacity * std::mem::size_of::<T>()
    }
}
