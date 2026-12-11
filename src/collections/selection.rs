//! Bounded track selection values; large sets and display order remain in SQL.
use crate::{
    collections::CollectionStamp,
    query::{Query, TrackId},
};

#[derive(Clone, Debug)]
pub enum Source {
    Songs(Query),
    Members {
        stamp: CollectionStamp,
        query: Query,
        order: MemberOrder,
    },
}
/// Playlist detail defaults to stored membership order. Explicit table sorting
/// changes display order only. Query still supplies the filter in Stored mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MemberOrder {
    #[default]
    Stored,
    Sorted,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelectionPoint {
    pub track: TrackId,
    pub checked: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelectionProgress {
    pub rows: u64,
    pub checked: u64,
    pub complete: bool,
    pub inspected: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelectionRow {
    pub track: TrackId,
    pub ordinal: u64,
    pub checked: bool,
}
/// Borrowed bounded projection, intentionally without Clone or owned extraction.
/// ```compile_fail
/// use kouphonic::collections::selection::SelectionPage;
/// fn escape(page: &SelectionPage) -> SelectionPage { page.clone() }
/// ```
#[derive(Debug)]
pub struct SelectionPage {
    rows: Vec<SelectionRow>,
    next_after: Option<u64>,
}
impl SelectionPage {
    pub(crate) fn new(rows: Vec<SelectionRow>, next_after: Option<u64>) -> Self {
        Self { rows, next_after }
    }
    pub fn rows(&self) -> impl ExactSizeIterator<Item = SelectionRowView<'_>> {
        self.rows.iter().map(SelectionRowView)
    }
    pub fn next_after(&self) -> Option<u64> {
        self.next_after
    }
}
#[derive(Debug)]
pub struct SelectionRowView<'a>(&'a SelectionRow);
impl SelectionRowView<'_> {
    pub fn track(&self) -> TrackId {
        self.0.track
    }
    pub fn ordinal(&self) -> u64 {
        self.0.ordinal
    }
    pub fn checked(&self) -> bool {
        self.0.checked
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelectionCleanup {
    pub removed_rows: usize,
    pub removed_set: bool,
    pub pending: bool,
}

/// Whole-table progress is a committed prefix, never a promise of atomicity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AllPhase {
    Preparing,
    Applying,
    Completed,
    Cancelled,
    Failed,
    Retired,
}
impl AllPhase {
    pub fn pending(self) -> bool {
        matches!(self, Self::Preparing | Self::Applying)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AllProgress {
    pub operation: u64,
    pub step: u64,
    pub checked: bool,
    pub phase: AllPhase,
    pub inspected: usize,
    pub visited: u64,
    pub applied: u64,
    pub checked_count: u64,
    pub total: Option<u64>,
}
/// Shared bounded receipt bookkeeping. Scope/stamp validation stays with each
/// worker owner. Only the last exact command may reconcile a duplicate step.
#[derive(Clone, Copy, Debug)]
pub(crate) struct AllState {
    pub progress: AllProgress,
    pub after: i64,
    pub cancelled_step: bool,
}
impl AllState {
    pub fn new(
        operation: u64,
        checked: bool,
        checked_count: u64,
        total: Option<u64>,
        phase: AllPhase,
    ) -> Self {
        Self {
            progress: AllProgress {
                operation,
                step: 0,
                checked,
                phase,
                inspected: 0,
                visited: 0,
                applied: 0,
                checked_count,
                total,
            },
            after: 0,
            cancelled_step: false,
        }
    }
    pub fn reconcile(
        &self,
        operation: u64,
        step: u64,
        cancel: bool,
    ) -> Result<bool, super::CollectionError> {
        if self.progress.operation != operation {
            return Err(super::CollectionError::Stale);
        }
        if step > 0 && self.progress.step == step && self.cancelled_step == cancel {
            return Ok(true);
        }
        if !self.progress.phase.pending() || self.progress.step.checked_add(1) != Some(step) {
            return Err(super::CollectionError::Stale);
        }
        Ok(false)
    }
}
