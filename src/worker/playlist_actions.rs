//! Distinct PlaylistId checkbox and bounded deletion protocol on the sole worker.
use super::*;
use crate::collections::selection::AllState;
pub use crate::collections::selection::{AllPhase, AllProgress};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScopeToken {
    owner: u64,
    id: i64,
    pub library_revision: u64,
    pub catalog_revision: u64,
    pub query_epoch: u64,
    pub display_epoch: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaptureToken {
    scope: ScopeToken,
    id: i64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureKind {
    SingleRow(PlaylistId),
    Checked,
}
pub use crate::collections::playlists::{DeleteOutcome, DeleteReceipt, PlaylistOrder};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeleteToken {
    owner: u64,
    receipt: DeleteReceipt,
}
impl DeleteToken {
    pub fn receipt(self) -> DeleteReceipt {
        self.receipt
    }
}
#[derive(Debug)]
pub enum Request {
    BeginAll {
        token: ScopeToken,
        operation: u64,
        checked: bool,
    },
    ContinueAll {
        token: ScopeToken,
        operation: u64,
        step: u64,
    },
    CancelAll {
        token: ScopeToken,
        operation: u64,
        step: u64,
    },
    RetireAll {
        token: ScopeToken,
        operation: u64,
    },
    AllSummary {
        token: ScopeToken,
        operation: u64,
    },
    OpenScope {
        catalog_revision: u64,
        query_epoch: u64,
        display_epoch: u64,
        descending: bool,
    },
    /// Read the current catalog revision while validating the displayed playlist.
    OpenDetailScope {
        expected: CollectionStamp,
        expected_name: std::sync::Arc<str>,
        epoch: u64,
    },
    Click {
        token: ScopeToken,
        playlist: PlaylistId,
        checked: bool,
    },
    InspectPoint {
        token: ScopeToken,
        playlist: PlaylistId,
    },
    OpenCapture {
        token: ScopeToken,
        kind: CaptureKind,
    },
    /// Detail intent retains the exact original content stamp. Validation and
    /// capture allocation occur in one SQL transaction, never Summary then act.
    OpenSingleCapture {
        token: ScopeToken,
        expected: CollectionStamp,
    },
    BuildCapture(CaptureToken),
    RetireCapture(CaptureToken),
    RetireScope(ScopeToken),
    Reclaim,
    BeginDelete(CaptureToken),
    ContinueDelete(DeleteToken),
    DeleteOutcome(DeleteToken),
    CancelDelete(DeleteToken),
    RetireDelete(DeleteToken),
    RecoverDelete(DeleteReceipt),
    RetireRecoveredDelete(DeleteReceipt),
}
impl Request {
    pub(super) fn terminal(&self) -> bool {
        matches!(
            self,
            Self::AllSummary { .. }
                | Self::CancelAll { .. }
                | Self::RetireAll { .. }
                | Self::RetireScope(_)
                | Self::RetireCapture(_)
                | Self::DeleteOutcome(_)
                | Self::CancelDelete(_)
                | Self::RetireDelete(_)
                | Self::RecoverDelete(_)
                | Self::RetireRecoveredDelete(_)
        )
    }
}
#[derive(Debug)]
pub enum Response {
    All {
        token: ScopeToken,
        progress: AllProgress,
    },
    Scope(ScopeToken),
    Point(bool),
    Capture(CaptureToken),
    Progress {
        inspected: usize,
        complete: bool,
        count: u64,
    },
    Done,
    Reclaimed {
        removed: usize,
        pending: bool,
    },
    Deleting(DeleteToken),
    Deleted(DeleteOutcome),
    Recovered(Option<DeleteOutcome>),
}
#[derive(Default)]
pub(super) struct State {
    all: Option<AllState>,
    all_highwater: u64,
    scope: Option<ScopeToken>,
    capture: Option<CaptureToken>,
    deletion: Option<(DeleteToken, bool)>,
}
impl State {
    fn scope(&self, t: ScopeToken, owner: u64) -> Result<(), LibraryError> {
        if self.scope == Some(t) && t.owner == owner {
            Ok(())
        } else {
            Err(CollectionError::Stale.into())
        }
    }
    fn capture(&self, t: CaptureToken, owner: u64) -> Result<(), LibraryError> {
        if self.capture == Some(t) && t.scope.owner == owner {
            Ok(())
        } else {
            Err(CollectionError::Stale.into())
        }
    }
    pub(super) fn input(
        &self,
        db: &Database,
        t: CaptureToken,
        owner: u64,
    ) -> Result<i64, LibraryError> {
        self.capture(t, owner)?;
        db.playlist_ready(t.id)?;
        Ok(t.id)
    }
    pub(super) fn transfer(&mut self, t: CaptureToken) {
        debug_assert_eq!(self.capture, Some(t));
        self.capture = None;
    }
    fn deletion(&mut self, t: DeleteToken, owner: u64) -> Result<&mut bool, LibraryError> {
        self.deletion
            .as_mut()
            .filter(|d| d.0 == t && t.owner == owner)
            .map(|d| &mut d.1)
            .ok_or_else(|| CollectionError::Stale.into())
    }
    fn outcome(db: &Database, t: DeleteToken) -> Result<DeleteOutcome, LibraryError> {
        db.playlist_delete_outcome(t.receipt)?
            .ok_or_else(|| CollectionError::Stale.into())
    }
    fn all_pending(&self) -> bool {
        self.all.is_some_and(|s| s.progress.phase.pending())
    }
    fn begin_all(
        &mut self,
        db: &Database,
        owner: u64,
        token: ScopeToken,
        operation: u64,
        checked: bool,
    ) -> Result<Response, LibraryError> {
        self.scope(token, owner)?;
        db.playlist_check_source(token.id)?;
        if let Some(all) = self.all
            && all.progress.operation == operation
        {
            if all.progress.checked != checked {
                return Err(CollectionError::Stale.into());
            }
            let progress = all.progress;
            return Ok(Response::All { token, progress });
        }
        if operation == 0 || operation <= self.all_highwater {
            return Err(CollectionError::Stale.into());
        }
        if self.all_pending() {
            return Err(CollectionError::Busy.into());
        }
        let state = AllState::new(
            operation,
            checked,
            db.playlist_checked_count(token.id)?,
            Some(db.playlist_count()?),
            AllPhase::Applying,
        );
        self.all_highwater = operation;
        self.all = Some(state);
        let progress = state.progress;
        Ok(Response::All { token, progress })
    }
    fn step_all(
        &mut self,
        db: &Database,
        owner: u64,
        token: ScopeToken,
        operation: u64,
        step: u64,
        cancel: bool,
    ) -> Result<Response, LibraryError> {
        self.scope(token, owner)?;
        let mut all = self.all.ok_or(CollectionError::Stale)?;
        if all.reconcile(operation, step, cancel)? {
            let progress = all.progress;
            return Ok(Response::All { token, progress });
        }
        let result = (|| -> Result<(), LibraryError> {
            self.scope(token, owner)?;
            db.playlist_check_source(token.id)?;
            if cancel {
                all.progress.phase = AllPhase::Cancelled;
                all.progress.inspected = 0;
            } else {
                let (after, inspected, applied, count) =
                    db.playlist_all_step(token.id, all.after, all.progress.checked)?;
                all.after = after;
                all.progress.inspected = inspected;
                all.progress.visited += inspected as u64;
                all.progress.applied += applied as u64;
                all.progress.checked_count = count;
                if inspected < 128 {
                    all.progress.phase = AllPhase::Completed;
                }
            }
            Ok(())
        })();
        if let Err(error) = result {
            all.progress.phase = AllPhase::Failed;
            all.progress.inspected = 0;
            self.all = Some(all);
            return Err(error);
        }
        all.progress.step = step;
        all.cancelled_step = cancel;
        self.all = Some(all);
        let progress = all.progress;
        Ok(Response::All { token, progress })
    }
    fn open_scope(
        &mut self,
        owner: u64,
        query_epoch: u64,
        display_epoch: u64,
        open: impl FnOnce() -> Result<(i64, u64, u64), LibraryError>,
    ) -> Result<Response, LibraryError> {
        if self.scope.is_some() {
            return Err(CollectionError::Busy.into());
        }
        let (id, catalog_revision, library_revision) = open()?;
        let token = ScopeToken {
            owner,
            id,
            library_revision,
            catalog_revision,
            query_epoch,
            display_epoch,
        };
        self.all_highwater = 0;
        self.scope = Some(token);
        Ok(Response::Scope(token))
    }

    pub(super) fn step(
        &mut self,
        db: &Database,
        owner: u64,
        request: Request,
    ) -> Result<Response, LibraryError> {
        let retire_all = matches!(&request, Request::RetireAll { .. });
        Ok(match request {
            Request::BeginAll {
                token,
                operation,
                checked,
            } => self.begin_all(db, owner, token, operation, checked)?,
            Request::ContinueAll {
                token,
                operation,
                step,
            } => self.step_all(db, owner, token, operation, step, false)?,
            Request::CancelAll {
                token,
                operation,
                step,
            } => self.step_all(db, owner, token, operation, step, true)?,
            Request::AllSummary { token, operation } | Request::RetireAll { token, operation } => {
                self.scope(token, owner)?;
                let all = self
                    .all
                    .as_mut()
                    .filter(|s| s.progress.operation == operation)
                    .ok_or(CollectionError::Stale)?;
                if retire_all {
                    if all.progress.phase.pending() {
                        return Err(CollectionError::Busy.into());
                    }
                    all.progress.phase = AllPhase::Retired;
                    all.progress.inspected = 0;
                }
                let progress = all.progress;
                Response::All { token, progress }
            }

            Request::OpenScope {
                catalog_revision,
                query_epoch,
                display_epoch,
                descending,
            } => self.open_scope(owner, query_epoch, display_epoch, || {
                let id = db.playlist_open_scope(catalog_revision, descending)?;
                Ok((id, catalog_revision, db.revision()?))
            })?,
            Request::OpenDetailScope {
                expected,
                expected_name,
                epoch,
            } => self.open_scope(owner, epoch, epoch, || {
                let (id, catalog) = db.playlist_open_detail_scope(expected, &expected_name)?;
                Ok((id, catalog, expected.library_revision))
            })?,
            Request::Click {
                token,
                playlist,
                checked,
            } => {
                self.scope(token, owner)?;
                if self.all_pending() {
                    return Err(CollectionError::Busy.into());
                }
                db.playlist_click(token.id, playlist, checked)?;
                Response::Done
            }
            Request::InspectPoint { token, playlist } => {
                self.scope(token, owner)?;
                Response::Point(db.playlist_point(token.id, playlist)?)
            }
            Request::OpenCapture { token, kind } => {
                self.scope(token, owner)?;
                if self.capture.is_some() || (self.all_pending() && kind == CaptureKind::Checked) {
                    return Err(CollectionError::Busy.into());
                }
                let id = db.playlist_open_capture(
                    token.id,
                    match kind {
                        CaptureKind::SingleRow(p) => Some(p),
                        CaptureKind::Checked => None,
                    },
                )?;
                let capture = CaptureToken { scope: token, id };
                self.capture = Some(capture);
                Response::Capture(capture)
            }
            Request::OpenSingleCapture { token, expected } => {
                self.scope(token, owner)?;
                if self.capture.is_some() {
                    return Err(CollectionError::Busy.into());
                }
                let id = db.playlist_open_single_capture_expected(token.id, expected)?;
                let capture = CaptureToken { scope: token, id };
                self.capture = Some(capture);
                Response::Capture(capture)
            }
            Request::BuildCapture(t) => {
                self.capture(t, owner)?;
                let (inspected, complete, count) = db.playlist_build_capture(t.scope.id, t.id)?;
                Response::Progress {
                    inspected,
                    complete,
                    count,
                }
            }
            Request::RetireCapture(t) => {
                self.capture(t, owner)?;
                db.playlist_retire(t.id)?;
                self.capture = None;
                Response::Done
            }
            Request::RetireScope(t) => {
                self.scope(t, owner)?;
                if let Some(c) = self.capture {
                    db.playlist_retire(c.id)?;
                    self.capture = None;
                }
                db.playlist_retire(t.id)?;
                self.all = None;
                self.scope = None;
                Response::Done
            }
            Request::Reclaim => {
                let (removed, pending) =
                    db.cleanup_playlist_chunk(self.deletion.map(|d| d.0.receipt.get()))?;
                Response::Reclaimed { removed, pending }
            }
            Request::BeginDelete(t) => {
                if self.deletion.is_some() {
                    return Err(CollectionError::Busy.into());
                }
                self.input(db, t, owner)?;
                db.playlist_begin_delete(t.id)?;
                let token = DeleteToken {
                    owner,
                    receipt: DeleteReceipt::new(t.id)?,
                };
                self.transfer(t);
                self.deletion = Some((token, false));
                Response::Deleting(token)
            }
            Request::ContinueDelete(t) => {
                let uncertain = self.deletion(t, owner)?;
                if *uncertain {
                    return Err(CollectionError::Busy.into());
                }
                *uncertain = true;
                db.playlist_delete_step(t.receipt.get())?;
                let outcome = Self::outcome(db, t)?;
                *self.deletion(t, owner)? = false;
                Response::Deleted(outcome)
            }
            Request::DeleteOutcome(t) => {
                self.deletion(t, owner)?;
                let outcome = Self::outcome(db, t)?;
                *self.deletion(t, owner)? = false;
                Response::Deleted(outcome)
            }
            Request::CancelDelete(t) => {
                self.deletion(t, owner)?;
                db.playlist_cancel_delete(t.receipt.get())?;
                let outcome = Self::outcome(db, t)?;
                *self.deletion(t, owner)? = false;
                Response::Deleted(outcome)
            }
            Request::RetireDelete(t) => {
                self.deletion(t, owner)?;
                db.playlist_cancel_delete(t.receipt.get())?;
                let outcome = Self::outcome(db, t)?;
                db.playlist_retire(t.receipt.get())?;
                self.deletion = None;
                Response::Deleted(outcome)
            }
            Request::RetireRecoveredDelete(receipt) => {
                if self.deletion.is_some_and(|d| d.0.receipt == receipt) {
                    return Err(CollectionError::Busy.into());
                }
                let outcome = db.playlist_delete_outcome(receipt)?;
                if let Some(outcome) = outcome {
                    if !outcome.complete {
                        return Err(CollectionError::Busy.into());
                    }
                    db.playlist_retire(receipt.get())?;
                }
                Response::Recovered(outcome)
            }
            Request::RecoverDelete(receipt) => {
                Response::Recovered(db.playlist_delete_outcome(receipt)?)
            }
        })
    }
}
#[cfg(test)]
#[path = "../../dev/tests/playlist_actions.rs"]
mod tests;
