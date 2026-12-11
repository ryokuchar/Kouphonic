//! Stage2b1: explicit bounded selection steps on the existing collection mailbox.
use super::*;
use crate::collections::selection::AllState;
pub use crate::collections::selection::*;
use crate::database::collection_selection::{Range, Scope};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScopeToken {
    owner: u64,
    id: i64,
    query_epoch: u64,
    display_epoch: u64,
}
impl ScopeToken {
    #[cfg(feature = "row-input-diagnostics")]
    pub fn diagnostic_parts(self) -> [u64; 4] {
        [
            self.owner,
            self.id as u64,
            self.query_epoch,
            self.display_epoch,
        ]
    }
    /// SQL set identity is never reused within this worker lifetime. A token
    /// from another worker is still rejected even if this scalar repeats.
    pub fn table_scope(self) -> u64 {
        self.id as u64
    }
    pub fn query_epoch(self) -> u64 {
        self.query_epoch
    }
    pub fn display_epoch(self) -> u64 {
        self.display_epoch
    }
}
/// Songs has no collection content revision. Library revision fences its data.
pub const SONGS_CONTENT_REVISION: u64 = 0;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScopeStamp {
    pub token: ScopeToken,
    pub library_revision: u64,
    pub collection: Option<CollectionStamp>,
}
impl ScopeStamp {
    pub fn content_revision(self) -> u64 {
        self.collection
            .map_or(SONGS_CONTENT_REVISION, |s| s.revision)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CheckedSummary {
    pub stamp: ScopeStamp,
    pub checked_count: u64,
    pub total_count: Option<u64>,
    pub all_pending: bool,
    pub range_pending: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaptureToken {
    scope: ScopeToken,
    id: i64,
}
#[cfg(feature = "row-input-diagnostics")]
impl CaptureToken {
    pub fn diagnostic_parts(self) -> [u64; 5] {
        [
            self.scope.owner,
            self.scope.id as u64,
            self.scope.query_epoch,
            self.scope.display_epoch,
            self.id as u64,
        ]
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureKind {
    SingleRow(TrackId),
    Checked,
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
        source: Source,
        query_epoch: u64,
        display_epoch: u64,
    },
    RebindPresentation {
        token: ScopeToken,
        registry: std::sync::Arc<crate::library_fields::FieldRegistry>,
        display_epoch: u64,
    },
    BuildScope(ScopeToken),
    InspectPoint {
        token: ScopeToken,
        track: TrackId,
    },
    /// Constant-size footer state; never prepares the full scope.
    Summary(ScopeToken),
    /// Inclusive physical membership ordinal (Stored), or prepared display rank
    /// (Sorted). Arbitrary starts and two viewport pages use the same bounded API.
    RichPage {
        token: ScopeToken,
        start: u64,
    },
    FieldPage {
        token: ScopeToken,
        projection: crate::library_fields::projection::ProjectionStamp,
        start: u64,
    },
    FieldAnchor {
        token: ScopeToken,
        projection: crate::library_fields::projection::ProjectionStamp,
        track: TrackId,
    },
    FieldNeighbor {
        token: ScopeToken,
        anchor: crate::library_fields::projection::FieldAnchor,
        direction: Navigation,
    },
    ScopePage {
        token: ScopeToken,
        after: Option<u64>,
    },
    Click {
        token: ScopeToken,
        track: TrackId,
        checked: bool,
        shift: bool,
    },
    ContinueRange(ScopeToken),
    OpenCapture {
        token: ScopeToken,
        kind: CaptureKind,
    },
    BuildCapture(CaptureToken),
    CapturePage {
        token: CaptureToken,
        after: Option<u64>,
    },
    RetireCapture(CaptureToken),
    RetireScope(ScopeToken),
    Reclaim,
}
impl Request {
    pub(super) fn has_payload(&self) -> bool {
        matches!(
            self,
            Self::ScopePage { .. } | Self::CapturePage { .. } | Self::RichPage { .. }
        )
    }
}
#[derive(Debug)]
pub enum Response {
    All {
        stamp: ScopeStamp,
        progress: AllProgress,
    },
    Scope {
        token: ScopeToken,
        library_revision: u64,
    },
    Rebound(CheckedSummary),
    Progress(SelectionProgress),
    Point(SelectionPoint),
    Summary(CheckedSummary),
    RichPage(super::views::RichPage),
    Fields(super::views::Fields),
    FieldAnchor(crate::library_fields::projection::FieldAnchor),
    FieldNeighbor(Option<crate::library_fields::projection::FieldAnchor>),
    RichProgress {
        stamp: ScopeStamp,
        progress: SelectionProgress,
    },
    Page(SelectionPage),
    Click {
        range_pending: bool,
    },
    Capture(CaptureToken),
    Done,
    Reclaimed(SelectionCleanup),
}
#[derive(Default)]
pub(in crate::worker) struct State {
    all: Option<AllState>,
    all_highwater: u64,
    scope: Option<(ScopeToken, Scope, Option<GenerationPin>)>,
    capture: Option<CaptureToken>,
    range: Option<Range>,
}
impl State {
    /// Validate before creating the action draft. The SQL capture remains owned
    /// by this state if any admission step fails.
    pub(super) fn action_input(
        &self,
        db: &Database,
        token: CaptureToken,
        owner: u64,
    ) -> Result<Scope, LibraryError> {
        let scope = self.capture(token, owner)?;
        db.check_capture_ready(scope, token.id)?;
        Ok(scope.clone())
    }
    pub(super) fn transfer_capture(&mut self, token: CaptureToken) -> i64 {
        debug_assert_eq!(self.capture, Some(token));
        self.capture = None;
        token.id
    }
    pub(in crate::worker) fn scope(
        &self,
        token: ScopeToken,
        owner: u64,
    ) -> Result<&Scope, LibraryError> {
        self.scope
            .as_ref()
            .filter(|s| s.0 == token && token.owner == owner)
            .map(|s| &s.1)
            .ok_or_else(|| CollectionError::Stale.into())
    }
    pub(in crate::worker) fn stamp(
        &self,
        token: ScopeToken,
        owner: u64,
    ) -> Result<ScopeStamp, LibraryError> {
        let scope = self.scope(token, owner)?;
        Ok(ScopeStamp {
            token,
            library_revision: scope.library,
            collection: scope.collection(),
        })
    }
    pub(super) fn rich_page(
        &self,
        db: &Database,
        owner: u64,
        token: ScopeToken,
        start: u64,
        builder: PageBuilder,
    ) -> Result<Response, LibraryError> {
        let scope = self.scope(token, owner)?;
        let stamp = self.stamp(token, owner)?;
        db.check_selection_scope(scope)?;
        if !scope.stored_order() && !db.selection_progress(scope.id, 0)?.complete {
            return Ok(Response::RichProgress {
                stamp,
                progress: db.step_selection_scope(scope)?,
            });
        }
        db.rich_selection_page(scope, stamp, start, builder)
            .map(Response::RichPage)
    }
    pub(super) fn field_page(
        &self,
        db: &Database,
        owner: u64,
        token: ScopeToken,
        projection: crate::library_fields::projection::ProjectionStamp,
        start: u64,
        builder: crate::page::FieldPageBuilder,
    ) -> Result<Response, LibraryError> {
        let scope = self.scope(token, owner)?;
        if projection.display_generation != token.display_epoch {
            return Err(CollectionError::Stale.into());
        }
        if !scope.stored_order() && !db.selection_progress(scope.id, 0)?.complete {
            return Ok(Response::RichProgress {
                stamp: self.stamp(token, owner)?,
                progress: db.step_selection_scope(scope)?,
            });
        }
        db.field_selection_page(scope, projection, start, builder)
            .map(|page| Response::Fields(super::views::Fields(page)))
    }
    fn capture(&self, token: CaptureToken, owner: u64) -> Result<&Scope, LibraryError> {
        if self.capture != Some(token) {
            return Err(CollectionError::Stale.into());
        }
        self.scope(token.scope, owner)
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
        db.check_selection_scope(self.scope(token, owner)?)?;
        if let Some(all) = self.all
            && all.progress.operation == operation
        {
            if all.progress.checked != checked {
                return Err(CollectionError::Stale.into());
            }
            let progress = all.progress;
            return Ok(Response::All {
                stamp: self.stamp(token, owner)?,
                progress,
            });
        }
        if operation == 0 || operation <= self.all_highwater {
            return Err(CollectionError::Stale.into());
        }
        if self.all_pending() || self.range.is_some() {
            return Err(CollectionError::Busy.into());
        }
        let scope = self.scope(token, owner)?;
        let p = db.selection_progress(scope.id, 0)?;
        let state = AllState::new(
            operation,
            checked,
            p.checked,
            p.complete.then_some(p.rows),
            if p.complete {
                AllPhase::Applying
            } else {
                AllPhase::Preparing
            },
        );
        self.all_highwater = operation;
        self.all = Some(state);
        let progress = state.progress;
        Ok(Response::All {
            stamp: self.stamp(token, owner)?,
            progress,
        })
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
            return Ok(Response::All {
                stamp: self.stamp(token, owner)?,
                progress,
            });
        }
        let result = (|| -> Result<(), LibraryError> {
            db.check_selection_scope(self.scope(token, owner)?)?;
            if cancel {
                all.progress.phase = AllPhase::Cancelled;
                all.progress.inspected = 0;
            } else {
                let scope = self.scope(token, owner)?.clone();
                let p = db.selection_progress(scope.id, 0)?;
                if !p.complete {
                    let p = db.step_selection_scope(&scope)?;
                    all.progress.inspected = p.inspected;
                    all.progress.visited += p.inspected as u64;
                    all.progress.checked_count = p.checked;
                    if p.complete {
                        all.progress.total = Some(p.rows);
                        all.progress.phase = AllPhase::Applying;
                    }
                } else {
                    let (after, inspected, count, total) = db.step_selection_all(
                        &scope,
                        all.after,
                        all.progress.checked,
                        self.capture.map(|c| c.id),
                    )?;
                    all.after = after;
                    all.progress.inspected = inspected;
                    all.progress.visited += inspected as u64;
                    all.progress.applied += inspected as u64;
                    all.progress.checked_count = count;
                    all.progress.total = Some(total);
                    if inspected < 128 {
                        all.progress.phase = AllPhase::Completed;
                    }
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
        Ok(Response::All {
            stamp: self.stamp(token, owner)?,
            progress,
        })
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
                Response::All {
                    stamp: self.stamp(token, owner)?,
                    progress,
                }
            }

            Request::OpenScope {
                source,
                query_epoch,
                display_epoch,
            } => {
                if self.scope.is_some() {
                    return Err(CollectionError::Busy.into());
                }
                let query = match &source {
                    Source::Songs(q) | Source::Members { query: q, .. } => q,
                };
                if query.group().is_some() && db.group_population_pending()? {
                    return Err(CollectionError::Busy.into());
                }
                let scope = db.begin_selection_scope(source)?;
                let pin = if let Some(stamp) = scope.collection() {
                    match db.pin_collection_generation(stamp) {
                        Ok(pin) => Some(pin),
                        Err(error) => {
                            db.retire_selection_set(scope.id)?;
                            return Err(error);
                        }
                    }
                } else {
                    None
                };
                let token = ScopeToken {
                    owner,
                    id: scope.id,
                    query_epoch,
                    display_epoch,
                };
                let library_revision = scope.library;
                self.all_highwater = 0;
                self.scope = Some((token, scope, pin));
                Response::Scope {
                    token,
                    library_revision,
                }
            }
            Request::RebindPresentation {
                token,
                registry,
                display_epoch,
            } => {
                if self.capture.is_some()
                    || self.range.is_some()
                    || self.all.is_some()
                    || display_epoch <= token.display_epoch
                {
                    return Err(CollectionError::Stale.into());
                }
                let scope =
                    db.rebind_selection_presentation(self.scope(token, owner)?, &registry)?;
                let progress = db.selection_progress(scope.id, 0)?;
                let renewed = ScopeToken {
                    display_epoch,
                    ..token
                };
                let stamp = ScopeStamp {
                    token: renewed,
                    library_revision: scope.library,
                    collection: scope.collection(),
                };
                self.scope.as_mut().unwrap().0 = renewed;
                self.scope.as_mut().unwrap().1 = scope;
                Response::Rebound(CheckedSummary {
                    stamp,
                    checked_count: progress.checked,
                    total_count: Some(progress.rows),
                    all_pending: false,
                    range_pending: false,
                })
            }
            Request::BuildScope(token) => {
                Response::Progress(db.step_selection_scope(self.scope(token, owner)?)?)
            }
            Request::InspectPoint { token, track } => {
                Response::Point(db.selection_point(self.scope(token, owner)?, track)?)
            }
            Request::Summary(token) => {
                let scope = self.scope(token, owner)?;
                db.check_selection_scope(scope)?;
                Response::Summary(CheckedSummary {
                    stamp: self.stamp(token, owner)?,
                    checked_count: db.selection_progress(scope.id, 0)?.checked,
                    total_count: {
                        let p = db.selection_progress(scope.id, 0)?;
                        p.complete.then_some(p.rows)
                    },
                    all_pending: self.all_pending(),
                    range_pending: self.range.is_some(),
                })
            }
            Request::RichPage { .. } => unreachable!("Rich pages require the admitted builder"),
            Request::FieldPage { .. } => unreachable!("Fields require the admitted builder"),
            Request::FieldAnchor {
                token,
                projection,
                track,
            } => {
                if projection.display_generation != token.display_epoch {
                    return Err(CollectionError::Stale.into());
                }
                Response::FieldAnchor(db.field_scope_anchor(
                    self.scope(token, owner)?,
                    projection,
                    track,
                )?)
            }
            Request::FieldNeighbor {
                token,
                anchor,
                direction,
            } => {
                if anchor.stamp.display_generation != token.display_epoch {
                    return Err(CollectionError::Stale.into());
                }
                Response::FieldNeighbor(db.field_scope_neighbor(
                    self.scope(token, owner)?,
                    anchor,
                    direction,
                )?)
            }
            Request::ScopePage { token, after } => {
                Response::Page(db.selection_page(self.scope(token, owner)?, token.id, after)?)
            }
            Request::Click {
                token,
                track,
                checked,
                shift,
            } => {
                if self.range.is_some() || self.all_pending() {
                    return Err(CollectionError::Busy.into());
                }
                self.range = db.click_selection(
                    self.scope(token, owner)?,
                    track,
                    checked,
                    shift,
                    self.capture.map(|c| c.id),
                )?;
                Response::Click {
                    range_pending: self.range.is_some(),
                }
            }
            Request::ContinueRange(token) => {
                let scope = self.scope(token, owner)?.clone();
                let Some(range) = self.range.as_mut() else {
                    return Err(CollectionError::Stale.into());
                };
                let complete =
                    db.step_selection_range(&scope, range, self.capture.map(|c| c.id))?;
                if complete {
                    self.range = None;
                }
                Response::Click {
                    range_pending: !complete,
                }
            }
            Request::OpenCapture { token, kind } => {
                if self.capture.is_some()
                    || self.range.is_some()
                    || (self.all_pending() && kind == CaptureKind::Checked)
                {
                    return Err(CollectionError::Busy.into());
                }
                let id = db.begin_selection_capture(
                    self.scope(token, owner)?,
                    match kind {
                        CaptureKind::SingleRow(track) => Some(track),
                        CaptureKind::Checked => None,
                    },
                )?;
                let capture = CaptureToken { scope: token, id };
                self.capture = Some(capture);
                Response::Capture(capture)
            }
            Request::BuildCapture(token) => Response::Progress(
                db.step_selection_capture(self.capture(token, owner)?, token.id)?,
            ),
            Request::CapturePage { token, after } => {
                let scope = self.capture(token, owner)?;
                db.check_capture_ready(scope, token.id)?;
                Response::Page(db.selection_page(scope, token.id, after)?)
            }
            Request::RetireCapture(token) => {
                self.capture(token, owner)?;
                db.retire_selection_set(token.id)?;
                self.capture = None;
                Response::Done
            }
            Request::RetireScope(token) => {
                self.scope(token, owner)?;
                if let Some(capture) = self.capture {
                    db.retire_selection_set(capture.id)?;
                }
                db.retire_selection_set(token.id)?;
                if let Some(pin) = self.scope.as_ref().unwrap().2 {
                    db.release_collection_generation(pin)?;
                }
                self.all = None;
                self.scope = None;
                self.capture = None;
                self.range = None;
                Response::Done
            }
            Request::Reclaim => Response::Reclaimed(db.cleanup_selection_chunk()?),
        })
    }
}

#[cfg(test)]
#[path = "../../dev/tests/collection_selection.rs"]
mod tests;
