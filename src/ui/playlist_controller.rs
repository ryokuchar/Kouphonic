//! Bounded playlist presentation protocols. SQL is the checkbox/capture owner.
//! No worker polling, file I/O, Slint objects or playback policy lives here.
use super::lifecycle::{TerminalDisposition, TerminalRecovery, TerminalWake};
use kouphonic::{
    application::CollectionControl,
    collections::{
        CollectionStamp, PlaylistId,
        playlists::{DeleteOutcome, DeleteReceipt},
    },
    worker::collections::{self as c, playlists as p},
};
use std::{collections::VecDeque, sync::Arc};

const PAGE_ROWS: usize = 128;
#[derive(Clone, Debug, PartialEq, Eq)]
enum ScopeBasis {
    Catalog(u64),
    Detail {
        stamp: CollectionStamp,
        name: Arc<str>,
    },
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct ScopeSpec {
    basis: ScopeBasis,
    query: u64,
    display: u64,
}
impl ScopeSpec {
    fn matches(&self, token: p::ScopeToken) -> bool {
        self.query == token.query_epoch
            && self.display == token.display_epoch
            && match self.basis {
                ScopeBasis::Catalog(catalog) => catalog == token.catalog_revision,
                ScopeBasis::Detail { stamp, .. } => stamp.library_revision == token.library_revision,
            }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageCheck {
    pub playlist: PlaylistId,
    pub checked: Option<bool>,
}
#[derive(Clone, Copy)]
struct Click {
    playlist: PlaylistId,
    old: bool,
    desired: bool,
}
#[derive(Clone, Copy)]
enum SelectionIntent {
    Point(Click),
    All(bool),
}
#[derive(Clone, Copy)]
enum SelectionPending {
    AllBegin(u64, bool),
    AllStep(u64, u64, bool),
    AllSummary(u64),
    AllRetire(u64),
    Open { query: u64, display: u64 },
    Retire,
    Reclaim,
    Inspect { playlist: PlaylistId, page: u64 },
    Click { click: Click, scope: p::ScopeToken },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReclaimFailure {
    pub local_ticket: u64,
    pub generation: u64,
    pub rolled_back: bool,
}
#[derive(Default)]
pub struct Selection {
    last_all: Option<p::AllProgress>,
    all: Option<p::AllProgress>,
    all_desired: Option<(u64, bool)>,
    all_serial: u64,
    all_cancel: bool,
    all_reconcile: bool,
    desired: Option<ScopeSpec>,
    scope: Option<p::ScopeToken>,
    retiring: bool,
    reclaim: bool,
    reclaim_again: bool,
    reclaim_generation: u64,
    pending_reclaim_generation: u64,
    reclaim_failure: Option<ReclaimFailure>,
    recovery: TerminalRecovery,
    page: Vec<PageCheck>,
    page_epoch: u64,
    checked_count: u64,
    clicks: VecDeque<SelectionIntent>,
    intended_all: Option<bool>,
    navigation_drain: bool,
    replacement: Option<ScopeSpec>,
    replacement_page: Option<Vec<PlaylistId>>,
    close_sealed: bool,
    serial: u64,
    pending: Option<(u64, SelectionPending)>,
    epoch: u64,
    pending_epoch: u64,
    error: Option<String>,
    halted: bool,
}
impl Selection {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn replace_scope(&mut self, catalog: u64, query: u64, display: u64) {
        self.replace(ScopeSpec {
            basis: ScopeBasis::Catalog(catalog),
            query,
            display,
        });
    }
    pub fn replace_detail_scope(&mut self, stamp: CollectionStamp, name: Arc<str>, epoch: u64) {
        self.replace(ScopeSpec {
            basis: ScopeBasis::Detail { stamp, name },
            query: epoch,
            display: epoch,
        });
    }
    fn replace(&mut self, spec: ScopeSpec) {
        if !self.clicks.is_empty()
            || self.all.is_some()
            || self.all_desired.is_some()
            || self.pending.is_some_and(|(_, p)| {
                matches!(
                    p,
                    SelectionPending::Click { .. }
                        | SelectionPending::AllBegin(..)
                        | SelectionPending::AllStep(..)
                        | SelectionPending::AllSummary(..)
                        | SelectionPending::AllRetire(..)
                )
            })
        {
            self.navigation_drain = true;
            if self.replacement.as_ref() != Some(&spec) {
                self.replacement_page = None;
            }
            self.replacement = Some(spec);
            return;
        }
        self.epoch = self
            .epoch
            .checked_add(1)
            .expect("Playlist scope epoch exhausted");
        self.last_all = None;
        self.all_desired = None;
        self.desired = Some(spec);
        self.retiring = true;
        self.clicks.clear();
        self.page.clear();
        self.checked_count = 0;
        if self.reclaim_failure.is_none() && !self.recovery.sql_unavailable() {
            self.error = None;
            self.halted = false;
        }
    }
    pub fn navigate(&mut self) {
        if !self.clicks.is_empty()
            || self.all.is_some()
            || self.all_desired.is_some()
            || self.pending.is_some_and(|(_, p)| {
                matches!(
                    p,
                    SelectionPending::Click { .. }
                        | SelectionPending::AllBegin(..)
                        | SelectionPending::AllStep(..)
                        | SelectionPending::AllSummary(..)
                        | SelectionPending::AllRetire(..)
                )
            })
        {
            self.navigation_drain = true;
            self.replacement = None;
            self.replacement_page = None;
        } else {
            self.leave();
        }
    }
    pub fn seal_close(&mut self) {
        self.close_sealed = true;
        self.clicks.clear();
        self.all_desired = None;
        self.intended_all = None;
        self.replacement = None;
        self.replacement_page = None;
        self.all_cancel = true;
    }
    pub fn leave(&mut self) {
        self.navigation_drain = false;
        self.replacement = None;
        self.replacement_page = None;
        self.intended_all = None;
        self.epoch = self
            .epoch
            .checked_add(1)
            .expect("Playlist scope epoch exhausted");
        if self.reclaim_failure.is_none() && !self.recovery.sql_unavailable() {
            self.halted = false;
            self.error = None;
        }
        self.last_all = None;
        self.all_desired = None;
        self.desired = None;
        self.retiring = true;
        self.clicks.clear();
        self.page.clear();
        self.checked_count = 0;
    }
    pub fn scope(&self) -> Option<p::ScopeToken> {
        self.scope
            .filter(|token| !self.retiring && self.desired.as_ref().is_some_and(|s| s.matches(*token)))
    }
    pub fn pending_open_matches(&self, local: u64, epoch: u64) -> bool {
        self.pending.is_some_and(|(id, pending)| id == local
            && matches!(pending, SelectionPending::Open { query, display } if query == epoch && display == epoch))
            && self.pending_epoch == self.epoch
    }
    pub fn set_page(&mut self, ids: &[PlaylistId]) -> Result<(), &'static str> {
        // Both stored pages were already admitted. Equal IDs/order need no
        // duplicate scan, allocation or new authority for an in-flight read.
        let unchanged = if self.navigation_drain {
            self.replacement_page.as_deref() == Some(ids)
        } else {
            self.page.iter().map(|row| row.playlist).eq(ids.iter().copied())
        };
        if unchanged {
            return Ok(());
        }
        if ids.len() > PAGE_ROWS || ids.iter().enumerate().any(|(i, id)| ids[..i].contains(id)) {
            return Err("Invalid playlist projection page.");
        }
        if self.navigation_drain {
            if self.replacement.is_some()
                && self.replacement_page.as_deref() != Some(ids)
            {
                self.replacement_page = Some(ids.to_vec());
            }
            return Ok(());
        }
        self.page_epoch = self
            .page_epoch
            .checked_add(1)
            .ok_or("Playlist page identity exhausted.")?;
        // Carry only matching current-page projections, never a complete checkbox set.
        let page = ids
            .iter()
            .map(|id| PageCheck {
                playlist: *id,
                checked: self
                    .page
                    .iter()
                    .find(|old| old.playlist == *id)
                    .and_then(|old| old.checked),
            })
            .collect();
        self.page = page;
        Ok(())
    }
    pub fn page_checks(&self) -> &[PageCheck] {
        &self.page
    }
    pub fn checked_count(&self) -> u64 {
        self.checked_count
    }
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
    pub fn busy(&self) -> bool {
        self.halted
            || self.all.is_some()
            || self.all_desired.is_some()
            || self.pending.is_some()
            || (self.retiring && self.scope.is_some())
            || self.reclaim
            || !self.clicks.is_empty()
            || (self.desired.is_some() && self.scope().is_none())
            || self.page.iter().any(|r| r.checked.is_none())
    }
    pub fn pending(&self) -> bool {
        self.busy()
    }
    pub fn all_progress(&self) -> Option<p::AllProgress> {
        self.all.or(self.last_all)
    }
    pub fn all_pending(&self) -> bool {
        self.all_desired.is_some() || self.all.is_some_and(|p| p.phase.pending())
    }
    pub fn input_ready(&self) -> bool {
        self.scope().is_some()
            && !self.navigation_drain
            && !self.close_sealed
            && !self.halted
            && !self.reclaim
            && self.clicks.len() < 256
            && self.page.iter().all(|r| r.checked.is_some())
    }
    pub fn presentation_available(&self) -> bool {
        !self.halted && !self.reclaim && (!self.busy() || self.input_ready())
    }
    pub fn intended_all(&self) -> Option<bool> {
        self.intended_all
    }
    fn intended(&self, playlist: PlaylistId, fallback: bool) -> bool {
        for intent in self.clicks.iter().rev() {
            match intent {
                SelectionIntent::Point(click) if click.playlist == playlist => {
                    return click.desired;
                }
                SelectionIntent::All(value) => return *value,
                _ => (),
            }
        }
        fallback
    }
    fn queued_value(&self, playlist: PlaylistId) -> Option<bool> {
        self.clicks.iter().rev().find_map(|intent| match intent {
            SelectionIntent::Point(click) if click.playlist == playlist => Some(click.desired),
            SelectionIntent::All(value) => Some(*value),
            _ => None,
        })
    }
    fn project_all(&mut self, progress: p::AllProgress) {
        if progress.phase == p::AllPhase::Failed {
            // Queued point edits captured optimistic old values from this
            // operation. A failed prefix is no longer a valid predecessor for
            // their count deltas; retain the failure and require fresh edits.
            self.clicks.clear();
            self.all_desired = None;
            self.intended_all = None;
            self.page.iter_mut().for_each(|row| row.checked = None);
        }
        if self.retiring {
            return;
        }
        self.checked_count = progress.checked_count;
        for index in 0..self.page.len() {
            let playlist = self.page[index].playlist;
            let value = match progress.phase {
                p::AllPhase::Failed => None,
                p::AllPhase::Cancelled => self.queued_value(playlist),
                _ => Some(self.intended(playlist, progress.checked)),
            };
            self.page[index].checked = value;
        }
    }
    #[cfg(test)]
    pub fn selection_ready(&self) -> bool {
        self.scope().is_some() && !self.busy()
    }
    pub fn select_all(&mut self, checked: bool) -> Result<(), &'static str> {
        if !self.input_ready() {
            return Err("Playlist selection input is unavailable or full.");
        }
        if (self.all.is_some() || self.all_desired.is_some())
            && self
                .clicks
                .iter()
                .all(|i| matches!(i, SelectionIntent::All(_)))
        {
            self.all_cancel = true;
        }
        self.clicks.push_back(SelectionIntent::All(checked));
        self.intended_all = Some(checked);
        for row in &mut self.page {
            row.checked = Some(checked);
        }
        Ok(())
    }
    pub fn cancel_all(&mut self) {
        self.clicks.clear();
        self.all_desired = None;
        self.all_cancel = true;
    }
    pub fn reconcile_all(&mut self, local: u64) -> Result<(), &'static str> {
        let (expected, pending) = self.pending.ok_or("No pending playlist request.")?;
        if expected != local
            || !matches!(
                pending,
                SelectionPending::AllBegin(..)
                    | SelectionPending::AllStep(..)
                    | SelectionPending::AllSummary(..)
                    | SelectionPending::AllRetire(..)
            )
        {
            return Err("Not a matching all-selection request.");
        }
        self.take(local)?;
        if let SelectionPending::AllBegin(operation, checked) = pending {
            self.all = Some(p::AllProgress {
                operation,
                step: 0,
                checked,
                phase: p::AllPhase::Preparing,
                inspected: 0,
                visited: 0,
                applied: 0,
                checked_count: self.checked_count,
                total: None,
            });
        } else if !matches!(
            pending,
            SelectionPending::AllStep(..)
                | SelectionPending::AllSummary(..)
                | SelectionPending::AllRetire(..)
        ) {
            return Err("Not an all-selection request.");
        }
        self.all_reconcile = true;
        Ok(())
    }
    /// The original action acknowledgment permits cleanup scheduling, never
    /// release of the current scope, checks or another live capture.
    pub fn action_retired(&mut self) {
        self.reclaim_generation = self
            .reclaim_generation
            .checked_add(1)
            .expect("Playlist reclamation generation exhausted");
        self.reclaim = true;
        self.reclaim_again |= self
            .pending
            .is_some_and(|(_, pending)| matches!(pending, SelectionPending::Reclaim));
    }
    pub fn reclaiming(&self) -> bool {
        self.reclaim
            || self
                .pending
                .is_some_and(|(_, pending)| matches!(pending, SelectionPending::Reclaim))
    }
    #[cfg(test)]
    pub fn reclaim_failure(&self) -> Option<ReclaimFailure> {
        self.reclaim_failure
    }
    pub fn can_retry_reclaim(&self) -> bool {
        self.halted
            && self.pending.is_none()
            && self.reclaim
            && !self.recovery.sql_unavailable()
            && self
                .reclaim_failure
                .is_some_and(|failure| failure.rolled_back)
    }
    pub fn reclaim_blocked(&self) -> Option<&str> {
        (self.reclaim_failure.is_some() && self.halted).then(|| {
            self.error
                .as_deref()
                .unwrap_or("Playlist scratch cleanup is blocked.")
        })
    }
    pub fn terminal_wakeup(&mut self, wake: TerminalWake) {
        if wake == TerminalWake::SqlUnavailable {
            self.recovery.admit(wake, false);
            return;
        }
        // Recovery is explicit, never a presentation/close/progress side effect.
        let retryable = self.can_retry_reclaim();
        if matches!(wake, TerminalWake::Retry(_)) && self.recovery.admit(wake, retryable) {
            self.halted = false;
        }
    }
    pub fn close_ready(&self) -> bool {
        self.scope.is_none()
            && self.all.is_none()
            && self.all_desired.is_none()
            && self.pending.is_none()
            && self.clicks.is_empty()
            && !self.reclaim
            && self.desired.is_none()
    }
    pub fn click(&mut self, id: PlaylistId, desired: bool) -> Result<(), &'static str> {
        if !self.input_ready() {
            return Err("Playlist selection input is unavailable or full.");
        }
        let old = self
            .page
            .iter()
            .find(|r| r.playlist == id)
            .and_then(|r| r.checked)
            .ok_or("Playlist checkbox is not ready.")?;
        self.last_all = None;
        self.intended_all = None;
        // Keep FIFO old->desired predecessors for exact acknowledged count deltas.
        if old != desired {
            self.clicks.push_back(SelectionIntent::Point(Click {
                playlist: id,
                old,
                desired,
            }));
        }
        if let Some(row) = self.page.iter_mut().find(|r| r.playlist == id) {
            row.checked = Some(desired);
        }
        Ok(())
    }
    /// Compatibility entry point; the header now means the entire catalog.
    #[cfg(test)]
    pub fn select_page(&mut self, desired: bool) -> Result<(), &'static str> {
        self.select_all(desired)
    }
    pub fn next(&mut self) -> Option<(u64, c::Request)> {
        if self.halted || self.pending.is_some() || self.recovery.sql_unavailable() {
            return None;
        }
        if self.close_sealed && !self.retiring && !self.reclaim && self.all.is_none() {
            return None;
        }
        if self.navigation_drain
            && self.clicks.is_empty()
            && self.all.is_none()
            && self.all_desired.is_none()
        {
            let replacement = self.replacement.take();
            let page = self.replacement_page.take();
            self.leave();
            self.desired = replacement;
            if let Some(ids) = page {
                self.set_page(&ids).ok()?;
            }
        }
        if !self.retiring
            && self.all.is_none()
            && self.all_desired.is_none()
            && let Some(SelectionIntent::All(checked)) = self.clicks.front().copied()
        {
            self.clicks.pop_front();
            self.all_serial = self
                .all_serial
                .checked_add(1)
                .expect("Playlist all identity exhausted");
            self.all_desired = Some((self.all_serial, checked));
        }
        let (pending, request) = if self.retiring && self.scope.is_some() {
            (
                SelectionPending::Retire,
                p::Request::RetireScope(self.scope?),
            )
        } else if self.reclaim {
            self.reclaim_again = false;
            self.pending_reclaim_generation = self.reclaim_generation;
            (SelectionPending::Reclaim, p::Request::Reclaim)
        } else if self.scope.is_none() {
            let spec = self.desired.as_ref()?;
            (
                SelectionPending::Open {
                    query: spec.query,
                    display: spec.display,
                },
                match &spec.basis {
                    ScopeBasis::Catalog(catalog) => p::Request::OpenScope {
                        catalog_revision: *catalog,
                        query_epoch: spec.query,
                        display_epoch: spec.display,
                        descending: false,
                    },
                    ScopeBasis::Detail { stamp, name } => p::Request::OpenDetailScope {
                        expected: *stamp,
                        expected_name: name.clone(),
                        epoch: spec.query,
                    },
                },
            )
        } else {
            self.retiring = false;
            let scope = self.scope()?;
            if let Some(all) = self.all {
                let operation = all.operation;
                if self.all_reconcile {
                    (
                        SelectionPending::AllSummary(operation),
                        p::Request::AllSummary {
                            token: scope,
                            operation,
                        },
                    )
                } else if !all.phase.pending() {
                    (
                        SelectionPending::AllRetire(operation),
                        p::Request::RetireAll {
                            token: scope,
                            operation,
                        },
                    )
                } else {
                    let step = all.step.checked_add(1)?;
                    (
                        SelectionPending::AllStep(operation, step, self.all_cancel),
                        if self.all_cancel {
                            p::Request::CancelAll {
                                token: scope,
                                operation,
                                step,
                            }
                        } else {
                            p::Request::ContinueAll {
                                token: scope,
                                operation,
                                step,
                            }
                        },
                    )
                }
            } else if let Some((operation, checked)) = self.all_desired {
                (
                    SelectionPending::AllBegin(operation, checked),
                    p::Request::BeginAll {
                        token: scope,
                        operation,
                        checked,
                    },
                )
            } else if let Some(SelectionIntent::Point(click)) = self.clicks.front().copied() {
                (
                    SelectionPending::Click { click, scope },
                    p::Request::Click {
                        token: scope,
                        playlist: click.playlist,
                        checked: click.desired,
                    },
                )
            } else {
                let row = self.page.iter().find(|r| r.checked.is_none())?;
                (
                    SelectionPending::Inspect {
                        playlist: row.playlist,
                        page: self.page_epoch,
                    },
                    p::Request::InspectPoint {
                        token: scope,
                        playlist: row.playlist,
                    },
                )
            }
        };
        self.serial = self
            .serial
            .checked_add(1)
            .expect("Playlist request identity exhausted");
        self.pending = Some((self.serial, pending));
        self.pending_epoch = self.epoch;
        Some((self.serial, c::Request::PlaylistsSelection(request)))
    }
    pub fn not_admitted(&mut self, local: u64) -> Result<(), &'static str> {
        self.take(local).map(|_| ())
    }
    fn take(&mut self, local: u64) -> Result<SelectionPending, &'static str> {
        let (expected, pending) = self.pending.ok_or("No pending playlist request.")?;
        if expected != local {
            return Err("Mismatched playlist request.");
        }
        self.pending = None;
        Ok(pending)
    }
    pub fn accept(&mut self, local: u64, response: &p::Response) -> Result<(), &'static str> {
        let pending = self.take(local)?;
        if matches!(pending, SelectionPending::Reclaim)
            && !matches!(response, p::Response::Reclaimed { .. })
        {
            let error = "Unexpected playlist reclamation response; cleanup ownership is preserved.";
            self.reclaim_failure = Some(ReclaimFailure {
                local_ticket: local,
                generation: self.pending_reclaim_generation,
                rolled_back: false,
            });
            self.error = Some(error.into());
            self.halted = true;
            self.recovery.failed();
            return Err(error);
        }
        match (pending, response) {
            (
                SelectionPending::AllBegin(operation, checked),
                p::Response::All { token, progress },
            ) if self.scope == Some(*token)
                && progress.operation == operation
                && progress.checked == checked =>
            {
                self.all = Some(*progress);
                if self.all_desired == Some((operation, checked)) {
                    self.all_desired = None;
                }
                self.all_cancel |= self.all_desired.is_some();
            }
            (
                SelectionPending::AllStep(operation, step, cancel),
                p::Response::All { token, progress },
            ) if self.scope == Some(*token)
                && progress.operation == operation
                && progress.step == step
                && (cancel == (progress.phase == p::AllPhase::Cancelled)) =>
            {
                self.all = Some(*progress);
                self.project_all(*progress);
            }
            (SelectionPending::AllSummary(operation), p::Response::All { token, progress })
                if self.scope == Some(*token) && progress.operation == operation =>
            {
                self.all = Some(*progress);
                self.all_reconcile = false;
                if self.all_desired.is_some_and(|p| p.0 == operation) {
                    self.all_desired = None;
                }
                self.all_cancel |= self.all_desired.is_some();
                self.project_all(*progress);
            }
            (SelectionPending::AllRetire(operation), p::Response::All { token, progress })
                if self.scope == Some(*token)
                    && progress.operation == operation
                    && progress.phase == p::AllPhase::Retired =>
            {
                self.last_all = self.all;
                self.all = None;
                self.all_cancel = false;
                self.all_reconcile = false;
                if self.clicks.is_empty() {
                    self.intended_all = None;
                }
            }
            (SelectionPending::Open { query, display }, p::Response::Scope(token)) => {
                self.scope = Some(*token);
                self.retiring = self.pending_epoch != self.epoch
                    || query != token.query_epoch
                    || display != token.display_epoch
                    || !self.desired.as_ref().is_some_and(|spec| spec.matches(*token));
                if !self.retiring {
                    self.checked_count = 0;
                }
            }
            (SelectionPending::Retire, p::Response::Done) => {
                self.all = None;
                self.all_cancel = false;
                self.all_reconcile = false;
                self.scope = None;
                self.reclaim = true;
            }
            (SelectionPending::Reclaim, p::Response::Reclaimed { pending, .. }) => {
                self.reclaim = *pending || std::mem::take(&mut self.reclaim_again);
                if !self.reclaim
                    && self.reclaim_failure.is_some_and(|failure| {
                        failure.generation <= self.pending_reclaim_generation
                    })
                {
                    self.reclaim_failure = None;
                    self.error = None;
                }
            }
            (SelectionPending::Inspect { playlist, page }, p::Response::Point(checked)) => {
                if !self.retiring
                    && page == self.page_epoch
                    && let Some(row) = self.page.iter_mut().find(|r| r.playlist == playlist)
                {
                    row.checked = Some(*checked);
                }
            }
            (SelectionPending::Click { click, scope }, p::Response::Done) => {
                self.clicks.pop_front();
                if self.clicks.is_empty() && self.all.is_none() {
                    self.intended_all = None;
                }
                if self.scope() == Some(scope) {
                    self.checked_count = match (click.old, click.desired) {
                        (false, true) => self.checked_count.checked_add(1),
                        (true, false) => self.checked_count.checked_sub(1),
                        _ => Some(self.checked_count),
                    }
                    .ok_or("Playlist checked count is inconsistent.")?;
                    let intended = self.intended(click.playlist, click.desired);
                    if let Some(row) = self.page.iter_mut().find(|r| r.playlist == click.playlist) {
                        row.checked = Some(intended);
                    }
                }
            }
            _ => {
                self.retiring = true;
                self.clicks.clear();
                return Err("Unexpected playlist selection response.");
            }
        }
        Ok(())
    }
    pub fn failure_is_read(&self, local: u64) -> Result<bool, &'static str> {
        let (expected, pending) = self.pending.ok_or("No pending playlist request.")?;
        if expected != local {
            return Err("Mismatched playlist request.");
        }
        Ok(matches!(
            pending,
            SelectionPending::Open { .. } | SelectionPending::Inspect { .. }
        ))
    }
    pub fn failure_refreshable(&self, local: u64) -> Result<bool, &'static str> {
        let read = self.failure_is_read(local)?;
        Ok(read
            || self
                .pending
                .is_some_and(|(_, pending)| matches!(pending, SelectionPending::Click { .. })))
    }
    #[cfg(test)]
    pub fn failed(&mut self, local: u64, error: &str) -> Result<bool, &'static str> {
        self.failed_reclaim(local, error, false)
    }
    pub fn failed_reclaim(
        &mut self,
        local: u64,
        error: &str,
        rolled_back: bool,
    ) -> Result<bool, &'static str> {
        let current = self.pending_epoch == self.epoch;
        if self
            .pending
            .is_some_and(|p| matches!(p.1, SelectionPending::AllStep(..)))
        {
            self.reconcile_all(local)?;
            self.all_cancel = true;
            if current {
                self.error = Some(error.chars().take(2048).collect());
            }
            return Ok(current);
        }
        let pending = self.take(local)?;
        if matches!(pending, SelectionPending::Reclaim) {
            self.reclaim_failure = Some(ReclaimFailure {
                local_ticket: local,
                generation: self.pending_reclaim_generation,
                rolled_back,
            });
            self.error = Some(error.chars().take(2048).collect());
            self.halted = true;
            self.recovery.failed();
            return Ok(true);
        }
        // A later, different failed phase supplies no Reclaim retry proof.
        self.reclaim_failure = None;
        if !current {
            // Original cleanup failures remain blocked and visible even when
            // navigation requested a newer scope. Never turn them into retries.
            if matches!(
                pending,
                SelectionPending::Retire | SelectionPending::Reclaim
            ) {
                self.error = Some(error.chars().take(2048).collect());
                self.halted = true;
                return Ok(true);
            }
            return Ok(false);
        }
        self.error = Some(error.chars().take(2048).collect());
        self.halted = true;
        self.retiring = true;
        self.clicks.clear();
        self.page.clear();
        self.checked_count = 0;
        Ok(true)
    }
}

/// Record controls run on Application's existing storage owner, never here.
pub enum DeleteStep {
    Request(Box<c::Request>),
    Control(CollectionControl),
}
impl DeleteStep {
    fn request(request: c::Request) -> Self {
        Self::Request(Box::new(request))
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DeletePhase {
    ReadRecord,
    Recover,
    RetireRecovered,
    Reclaim,
    Idle,
    Capture,
    Build,
    AwaitConfirmation,
    Begin,
    WriteRecord,
    Continue,
    Outcome,
    Cancel,
    Retire,
    CaptureRetire,
    ReadAfterFailure,
    ClearRecord,
    Halt,
}
pub struct Deletion {
    phase: DeletePhase,
    pending: Option<(u64, DeletePhase)>,
    serial: u64,
    scope: Option<p::ScopeToken>,
    kind: Option<p::CaptureKind>,
    expected_single: Option<CollectionStamp>,
    capture: Option<p::CaptureToken>,
    capture_count: u64,
    token: Option<p::DeleteToken>,
    receipt: Option<DeleteReceipt>,
    record_written: bool,
    cancelled: bool,
    confirmed: bool,
    transferred: bool,
    startup_ready: bool,
    terminal: Option<DeleteOutcome>,
    error: Option<String>,
    retirement_uncertain: bool,
    recovery: TerminalRecovery,
}
impl Default for Deletion {
    fn default() -> Self {
        Self {
            phase: DeletePhase::ReadRecord,
            pending: None,
            serial: 0,
            scope: None,
            kind: None,
            expected_single: None,
            capture: None,
            capture_count: 0,
            token: None,
            receipt: None,
            record_written: false,
            cancelled: false,
            confirmed: false,
            transferred: false,
            startup_ready: false,
            terminal: None,
            error: None,
            retirement_uncertain: false,
            recovery: TerminalRecovery::default(),
        }
    }
}
impl Deletion {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn startup_ready(&self) -> bool {
        self.startup_ready
    }
    pub fn is_idle(&self) -> bool {
        self.phase == DeletePhase::Idle && self.pending.is_none()
    }
    pub fn busy(&self) -> bool {
        !self.is_idle()
    }
    /// An unresolved persisted receipt can remain preserved after all live owners retire.
    pub fn close_ready(&self) -> bool {
        self.pending.is_none()
            && self.token.is_none()
            && self.capture.is_none()
            && matches!(self.phase, DeletePhase::Idle | DeletePhase::Halt)
    }
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
    pub fn terminal_outcome(&self) -> Option<DeleteOutcome> {
        self.terminal.filter(|o| o.complete)
    }
    #[cfg(test)]
    pub fn outcome(&self) -> Option<DeleteOutcome> {
        self.terminal
    }
    pub fn transferred(&self) -> bool {
        self.transferred
    }
    #[cfg(test)]
    pub fn receipt(&self) -> Option<DeleteReceipt> {
        self.receipt
    }
    pub fn prepare(
        &mut self,
        scope: p::ScopeToken,
        kind: p::CaptureKind,
    ) -> Result<(), &'static str> {
        if self.recovery.sql_unavailable() || !self.is_idle() || !self.startup_ready {
            return Err("Playlist deletion recovery or another deletion is pending.");
        }
        self.scope = Some(scope);
        self.kind = Some(kind);
        self.expected_single = None;
        self.capture = None;
        self.capture_count = 0;
        self.token = None;
        self.receipt = None;
        self.record_written = false;
        self.cancelled = false;
        self.confirmed = false;
        self.transferred = false;
        self.terminal = None;
        self.error = None;
        self.retirement_uncertain = false;
        self.recovery = TerminalRecovery::default();
        self.phase = DeletePhase::Capture;
        Ok(())
    }
    pub fn prepare_single(
        &mut self,
        scope: p::ScopeToken,
        expected: CollectionStamp,
    ) -> Result<(), &'static str> {
        let kouphonic::collections::CollectionId::Playlist(id) = expected.id else {
            return Err("Detail deletion requires a Playlist identity.");
        };
        self.prepare(scope, p::CaptureKind::SingleRow(id))?;
        self.expected_single = Some(expected);
        Ok(())
    }
    /// Convenience for an already confirmed request. UI dialogs use prepare/confirm.
    #[cfg(test)]
    pub fn begin(
        &mut self,
        scope: p::ScopeToken,
        kind: p::CaptureKind,
    ) -> Result<(), &'static str> {
        self.prepare(scope, kind)?;
        self.confirmed = true;
        Ok(())
    }
    pub fn capture_ready(&self) -> bool {
        self.phase == DeletePhase::AwaitConfirmation && self.pending.is_none() && !self.cancelled
    }
    pub fn captured_count(&self) -> Option<u64> {
        self.capture_ready().then_some(self.capture_count)
    }
    #[cfg(test)]
    pub fn capture_token(&self) -> Option<p::CaptureToken> {
        self.capture.filter(|_| self.capture_ready())
    }
    pub fn confirm(&mut self) -> Result<(), &'static str> {
        if !self.capture_ready() {
            return Err("Playlist deletion capture is not ready for confirmation.");
        }
        self.confirmed = true;
        self.phase = DeletePhase::Begin;
        Ok(())
    }
    pub fn cancel(&mut self) {
        if !self.is_idle() {
            self.cancelled = true;
        }
    }
    pub fn next(&mut self) -> Option<(u64, DeleteStep)> {
        if self.recovery.sql_unavailable()
            || self.pending.is_some()
            || matches!(self.phase, DeletePhase::Idle | DeletePhase::Halt)
        {
            return None;
        }
        if self.cancelled
            && matches!(
                self.phase,
                DeletePhase::Capture
                    | DeletePhase::Build
                    | DeletePhase::AwaitConfirmation
                    | DeletePhase::Begin
            )
        {
            self.phase = if self.capture.is_some() {
                DeletePhase::CaptureRetire
            } else {
                DeletePhase::Reclaim
            };
        }
        if self.cancelled && self.phase == DeletePhase::Continue {
            self.phase = DeletePhase::Cancel;
        }
        let step = match self.phase {
            DeletePhase::ReadRecord | DeletePhase::ReadAfterFailure => {
                DeleteStep::Control(CollectionControl::ReadDeleteRecord)
            }
            DeletePhase::WriteRecord => {
                DeleteStep::Control(CollectionControl::WriteDeleteRecord(self.receipt?))
            }
            DeletePhase::ClearRecord => {
                DeleteStep::Control(CollectionControl::ClearDeleteRecord(self.receipt?))
            }
            DeletePhase::Recover => DeleteStep::request(c::Request::PlaylistsSelection(
                p::Request::RecoverDelete(self.receipt?),
            )),
            DeletePhase::RetireRecovered => DeleteStep::request(c::Request::PlaylistsSelection(
                p::Request::RetireRecoveredDelete(self.receipt?),
            )),
            DeletePhase::Reclaim => {
                DeleteStep::request(c::Request::PlaylistsSelection(p::Request::Reclaim))
            }
            DeletePhase::Capture => DeleteStep::request(c::Request::PlaylistsSelection(
                if let Some(expected) = self.expected_single {
                    p::Request::OpenSingleCapture {
                        token: self.scope?,
                        expected,
                    }
                } else {
                    p::Request::OpenCapture {
                        token: self.scope?,
                        kind: self.kind?,
                    }
                },
            )),
            DeletePhase::Build => DeleteStep::request(c::Request::PlaylistsSelection(
                p::Request::BuildCapture(self.capture?),
            )),
            DeletePhase::Begin => DeleteStep::request(c::Request::PlaylistsSelection(
                p::Request::BeginDelete(self.capture?),
            )),
            DeletePhase::Continue => {
                if !self.record_written {
                    self.halt(
                        "Deletion cannot continue without its durable receipt acknowledgment.",
                    );
                    return None;
                }
                DeleteStep::request(c::Request::PlaylistsSelection(p::Request::ContinueDelete(
                    self.token?,
                )))
            }
            DeletePhase::Outcome => DeleteStep::request(c::Request::PlaylistsSelection(
                p::Request::DeleteOutcome(self.token?),
            )),
            DeletePhase::Cancel => DeleteStep::request(c::Request::PlaylistsSelection(
                p::Request::CancelDelete(self.token?),
            )),
            DeletePhase::Retire => DeleteStep::request(c::Request::PlaylistsSelection(
                p::Request::RetireDelete(self.token?),
            )),
            DeletePhase::CaptureRetire => DeleteStep::request(c::Request::PlaylistsSelection(
                p::Request::RetireCapture(self.capture?),
            )),
            _ => return None,
        };
        self.serial = self
            .serial
            .checked_add(1)
            .expect("Playlist deletion request identity exhausted");
        self.pending = Some((self.serial, self.phase));
        Some((self.serial, step))
    }
    fn take(&mut self, local: u64) -> Result<DeletePhase, &'static str> {
        let (expected, phase) = self.pending.ok_or("No pending deletion request.")?;
        if expected != local {
            return Err("Mismatched deletion request.");
        }
        self.pending = None;
        Ok(phase)
    }
    pub fn not_admitted(&mut self, local: u64) -> Result<(), &'static str> {
        self.take(local)?;
        self.retire_unacquired_startup_read();
        Ok(())
    }
    fn halt(&mut self, error: &str) {
        self.error = Some(error.chars().take(2048).collect());
        self.phase = DeletePhase::Halt;
        self.recovery.failed();
    }
    fn valid_outcome(&self, outcome: DeleteOutcome) -> bool {
        self.receipt == Some(outcome.receipt)
            && outcome
                .deleted
                .checked_add(outcome.skipped)
                .is_some_and(|n| n <= outcome.total)
    }
    pub fn accept_record(
        &mut self,
        local: u64,
        receipt: Option<DeleteReceipt>,
    ) -> Result<(), &'static str> {
        let phase = self.take(local)?;
        match phase {
            DeletePhase::ReadRecord => {
                self.receipt = receipt;
                self.record_written = receipt.is_some();
                self.phase = if receipt.is_some() {
                    DeletePhase::Recover
                } else {
                    DeletePhase::Reclaim
                };
            }
            DeletePhase::WriteRecord => {
                if receipt != self.receipt || receipt.is_none() {
                    self.error = Some("Deletion receipt acknowledgment did not match.".into());
                    self.cancelled = true;
                    self.phase = DeletePhase::Cancel;
                } else {
                    self.record_written = true;
                    self.phase = if self.cancelled {
                        DeletePhase::Cancel
                    } else {
                        DeletePhase::Continue
                    };
                }
            }
            DeletePhase::ReadAfterFailure => {
                if receipt.is_none() {
                    self.receipt = None;
                    self.record_written = false;
                    self.phase = DeletePhase::Reclaim;
                } else if receipt == self.receipt {
                    self.record_written = true;
                    self.phase = DeletePhase::ClearRecord;
                } else {
                    self.halt(
                        "A different deletion receipt exists; existing bytes were preserved.",
                    );
                }
            }
            DeletePhase::ClearRecord => {
                if receipt.is_some() {
                    self.halt("Deletion record removal was not acknowledged.");
                } else {
                    self.receipt = None;
                    self.record_written = false;
                    self.phase = DeletePhase::Reclaim;
                }
            }
            _ => return Err("Unexpected deletion receipt response."),
        }
        Ok(())
    }
    pub fn accept_response(
        &mut self,
        local: u64,
        response: &p::Response,
    ) -> Result<(), &'static str> {
        let phase = self.take(local)?;
        match (phase, response) {
            (DeletePhase::Capture, p::Response::Capture(token)) => {
                self.capture = Some(*token);
                self.capture_count = if matches!(self.kind, Some(p::CaptureKind::SingleRow(_))) {
                    1
                } else {
                    0
                };
                self.phase = if matches!(self.kind, Some(p::CaptureKind::Checked)) {
                    DeletePhase::Build
                } else if self.confirmed {
                    DeletePhase::Begin
                } else {
                    DeletePhase::AwaitConfirmation
                };
            }
            (
                DeletePhase::Build,
                p::Response::Progress {
                    complete, count, ..
                },
            ) => {
                self.capture_count = *count;
                self.phase = if *complete {
                    if self.confirmed {
                        DeletePhase::Begin
                    } else {
                        DeletePhase::AwaitConfirmation
                    }
                } else {
                    DeletePhase::Build
                }
            }
            (DeletePhase::Begin, p::Response::Deleting(token)) => {
                self.token = Some(*token);
                self.receipt = Some(token.receipt());
                self.capture = None;
                self.transferred = true;
                self.phase = DeletePhase::WriteRecord;
            }
            (
                DeletePhase::Continue
                | DeletePhase::Outcome
                | DeletePhase::Cancel
                | DeletePhase::Retire,
                p::Response::Deleted(outcome),
            ) => {
                if !self.valid_outcome(*outcome) {
                    self.halt("Deletion result identity or counters did not match.");
                    return Err("Invalid deletion outcome.");
                }
                if matches!(phase, DeletePhase::Cancel | DeletePhase::Retire) && !outcome.complete {
                    self.halt("Deletion cancellation or retirement was not terminal.");
                    return Err("Nonterminal deletion retirement.");
                }
                self.terminal = Some(*outcome);
                self.phase = if phase == DeletePhase::Retire {
                    self.token = None;
                    if self.record_written {
                        DeletePhase::ClearRecord
                    } else {
                        DeletePhase::ReadAfterFailure
                    }
                } else if outcome.complete {
                    DeletePhase::Retire
                } else if self.cancelled || phase == DeletePhase::Outcome {
                    DeletePhase::Cancel
                } else {
                    DeletePhase::Continue
                };
            }
            (DeletePhase::Recover, p::Response::Recovered(Some(outcome))) => {
                if !self.valid_outcome(*outcome) || !outcome.complete {
                    self.halt("Recovered deletion is inconsistent or not terminal; mutation was not resumed.");
                } else {
                    self.terminal = Some(*outcome);
                    self.phase = DeletePhase::RetireRecovered;
                }
            }
            (DeletePhase::Recover, p::Response::Recovered(None)) => {
                self.halt("Deletion receipt was not retained; no mutation or replay was inferred.")
            }
            (DeletePhase::RetireRecovered, p::Response::Recovered(Some(outcome))) => {
                if !self.valid_outcome(*outcome) || !outcome.complete {
                    self.halt("Recovered deletion retirement was not acknowledged.");
                } else {
                    self.terminal = Some(*outcome);
                    self.token = None;
                    self.phase = DeletePhase::ClearRecord;
                }
            }
            (DeletePhase::RetireRecovered, p::Response::Recovered(None)) => self.halt(
                "Deletion retirement outcome is unavailable; existing receipt was preserved.",
            ),
            (DeletePhase::CaptureRetire, p::Response::Done) => {
                self.capture = None;
                self.phase = DeletePhase::Reclaim;
            }
            (DeletePhase::Reclaim, p::Response::Reclaimed { pending, .. }) => {
                if !pending {
                    self.phase = DeletePhase::Idle;
                    self.startup_ready = true;
                }
            }
            _ => {
                self.halt("Unexpected deletion response; owner and receipt were retained.");
                return Err("Unexpected deletion response.");
            }
        }
        Ok(())
    }
    pub fn failed(&mut self, local: u64, error: &str) -> Result<(), &'static str> {
        let phase = self.take(local)?;
        self.error = Some(error.chars().take(2048).collect());
        self.cancelled = true;
        self.phase = match phase {
            DeletePhase::Capture => DeletePhase::Reclaim,
            DeletePhase::Build | DeletePhase::Begin => {
                if self.capture.is_some() {
                    DeletePhase::CaptureRetire
                } else {
                    DeletePhase::Halt
                }
            }
            DeletePhase::WriteRecord => DeletePhase::Cancel,
            DeletePhase::Continue => DeletePhase::Outcome,
            DeletePhase::Retire => {
                self.retirement_uncertain = true;
                DeletePhase::Outcome
            }
            DeletePhase::Outcome if self.retirement_uncertain => DeletePhase::Recover,
            _ => DeletePhase::Halt,
        };
        if self.phase == DeletePhase::Halt {
            self.recovery.failed();
        }
        Ok(())
    }
    pub fn terminal_wakeup(&mut self, wake: TerminalWake) -> TerminalDisposition {
        if matches!(wake, TerminalWake::Closing | TerminalWake::SqlUnavailable) {
            self.cancel();
        }
        if self.recovery.admit(wake, self.phase == DeletePhase::Halt)
            && self.retry_terminal().is_err()
        {
            self.recovery.preserve();
        }
        self.retire_unacquired_startup_read();
        self.recovery.disposition()
    }
    /// A never-accepted initial receipt inspection owns no SQL grant. Keep any
    /// persisted record untouched and startup unavailable, but do not require
    /// an impossible SQL read to retire this purely local frontend owner.
    fn retire_unacquired_startup_read(&mut self) {
        if self.recovery.sql_unavailable()
            && self.phase == DeletePhase::ReadRecord
            && self.pending.is_none()
            && self.scope.is_none()
            && self.capture.is_none()
            && self.token.is_none()
            && self.receipt.is_none()
            && !self.record_written
            && !self.retirement_uncertain
        {
            self.halt("Deletion startup inspection unavailable; persisted recovery state is preserved.");
        }
    }
    pub fn terminal_disposition(&self) -> TerminalDisposition {
        self.recovery.disposition()
    }
    /// Explicitly retry only terminal read/retirement work; never resume deletion.
    pub fn retry_terminal(&mut self) -> Result<(), &'static str> {
        if self.recovery.sql_unavailable() {
            return Err("The original SQL owner is unavailable; ownership was preserved.");
        }
        if self.phase != DeletePhase::Halt || self.pending.is_some() {
            return Err("No halted terminal deletion work.");
        }
        self.phase = if self.capture.is_some() {
            DeletePhase::CaptureRetire
        } else if self.token.is_some() {
            DeletePhase::Outcome
        } else if self.receipt.is_some() && !self.record_written {
            DeletePhase::ReadAfterFailure
        } else if self.receipt.is_some() {
            DeletePhase::Recover
        } else {
            DeletePhase::ReadRecord
        };
        self.cancelled = true;
        Ok(())
    }
}

#[cfg(test)]
library_fixture_tests! {
    #[path = "../../dev/tests/playlist_controller.rs"]
    mod tests;
}
