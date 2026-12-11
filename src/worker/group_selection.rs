//! Typed group catalog checks. Navigation handles remain a separate authority.
use super::*;
use crate::{
    collections::selection::{AllPhase, AllProgress, AllState},
    database::group_selection::{GroupCapture, GroupScope},
    library_fields::{FieldId, projection::RegistryStamp},
    query::GroupId,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CatalogOrder {
    MissingFoldedAscV1,
}
/// Original complete document from the matching durable/mirror ACK. Cloning
/// shares its charged owner; length is checked before mailbox admission.
#[derive(Clone, Debug)]
pub struct RegistryDocument(Arc<[u8]>);
impl RegistryDocument {
    pub fn new(document: Arc<[u8]>) -> Result<Self, LibraryError> {
        if document.is_empty() || document.len() > crate::settings::MAX_SETTINGS_BYTES {
            return Err(LibraryError::InvalidSchema);
        }
        Ok(Self(document))
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScopeToken {
    owner: u64,
    id: i64,
    pub field: FieldId,
    pub registry: RegistryStamp,
    pub library_revision: u64,
    pub catalog_epoch: u64,
    pub order: CatalogOrder,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaptureToken {
    owner: u64,
    id: i64,
    scope: ScopeToken,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CatalogPageReceipt {
    owner: u64,
    serial: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplayProof {
    scope: ScopeToken,
    page: CatalogPageReceipt,
    pub page_request: u64,
    pub display_generation: u64,
    publication: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CheckHandle {
    pub display: DisplayProof,
    pub group: GroupId,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureKind {
    Checked,
    SingleRow(CheckHandle),
}
#[derive(Clone, Copy, Debug)]
pub struct PageCheck {
    pub group: GroupId,
    pub checked: bool,
}
const _: () = assert!(std::mem::size_of::<[Option<PageCheck>; 128]>() <= 8192);
#[derive(Clone, Copy, Debug)]
pub struct Summary {
    pub scope: ScopeToken,
    pub checked_count: u64,
    pub total_count: Option<u64>,
    pub all_pending: bool,
}
#[derive(Debug)]
pub enum Request {
    OpenScope {
        field: FieldId,
        registry: RegistryStamp,
        registry_document: RegistryDocument,
        library_revision: u64,
        catalog_epoch: u64,
        order: CatalogOrder,
    },
    ContinueScope(ScopeToken),
    Summary(ScopeToken),
    BindPage {
        token: ScopeToken,
        receipt: CatalogPageReceipt,
        page_request: u64,
        display_generation: u64,
    },
    Click {
        handle: CheckHandle,
        checked: bool,
    },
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
    AllSummary {
        token: ScopeToken,
        operation: u64,
    },
    RetireAll {
        token: ScopeToken,
        operation: u64,
    },
    OpenCapture {
        token: ScopeToken,
        kind: CaptureKind,
    },
    BuildCapture(CaptureToken),
    CaptureSummary(CaptureToken),
    RetireCapture(CaptureToken),
    RetireScope(ScopeToken),
    Reclaim,
}
impl Request {
    pub(crate) fn terminal(&self) -> bool {
        matches!(
            self,
            Self::CancelAll { .. }
                | Self::AllSummary { .. }
                | Self::RetireAll { .. }
                | Self::RetireCapture(_)
                | Self::RetireScope(_)
                | Self::Reclaim
        )
    }
}
#[derive(Debug)]
#[allow(clippy::large_enum_variant)]
pub enum Response {
    Scope(ScopeToken),
    Summary(Summary),
    Progress {
        inspected: usize,
        complete: bool,
        count: u64,
    },
    PageChecks {
        proof: DisplayProof,
        checks: [Option<PageCheck>; 128],
        len: usize,
    },
    All {
        token: ScopeToken,
        progress: AllProgress,
    },
    Capture(CaptureToken),
    Done,
    Reclaimed {
        removed: usize,
        pending: bool,
    },
}
struct CatalogPage {
    receipt: CatalogPageReceipt,
    field: FieldId,
    registry: RegistryStamp,
    library: u64,
    ids: [Option<GroupId>; 128],
    len: usize,
}
#[derive(Default)]
pub(super) struct State {
    // Fatal admission unwind: never replay or drop unresolved draft/pin owners.
    pub(super) admission_failure: Option<super::actions::GroupAdmissionOwnership>,
    scope: Option<(ScopeToken, GroupScope)>,
    capture: Option<(CaptureToken, GroupCapture)>,
    action_owned: bool,
    all: Option<AllState>,
    all_highwater: u64,
    page: Option<CatalogPage>,
    display: Option<DisplayProof>,
    serial: u64,
}
impl State {
    fn serial(&mut self) -> Result<u64, LibraryError> {
        self.serial = self
            .serial
            .checked_add(1)
            .ok_or(CollectionError::Exhausted)?;
        Ok(self.serial)
    }
    fn scope(&self, token: ScopeToken, owner: u64) -> Result<&GroupScope, LibraryError> {
        self.scope
            .as_ref()
            .filter(|(t, s)| {
                *t == token && t.owner == owner && s.source.epoch == token.catalog_epoch
            })
            .map(|s| &s.1)
            .ok_or_else(|| CollectionError::Stale.into())
    }
    fn capture(&self, token: CaptureToken, owner: u64) -> Result<&GroupCapture, LibraryError> {
        self.capture
            .as_ref()
            .filter(|(t, _)| *t == token && t.owner == owner)
            .map(|c| &c.1)
            .ok_or_else(|| CollectionError::Stale.into())
    }
    fn pending(&self) -> bool {
        self.all.is_some_and(|a| a.progress.phase.pending())
    }
    fn invalidate_display(&mut self) {
        self.display = None;
    }
    fn handle(&self, h: CheckHandle, owner: u64) -> Result<&GroupScope, LibraryError> {
        let scope = self.scope(h.display.scope, owner)?;
        let page = self
            .page
            .as_ref()
            .filter(|p| p.receipt == h.display.page)
            .ok_or(CollectionError::Stale)?;
        if self.display != Some(h.display) || !page.ids[..page.len].contains(&Some(h.group)) {
            return Err(CollectionError::Stale.into());
        }
        Ok(scope)
    }
    /// Called only by the original FieldGroups completion before publication.
    /// The caller retains the original rich reply reservation independently.
    pub(super) fn catalog_page(
        &mut self,
        db: &Database,
        owner: u64,
        page: &crate::database::field_groups::GroupPage,
    ) -> Result<CatalogPageReceipt, LibraryError> {
        db.group_source(page.field(), page.registry(), page.library_revision(), 1)?;
        if page.rows().len() > 128 {
            return Err(CollectionError::BatchTooLarge.into());
        }
        let receipt = CatalogPageReceipt {
            owner,
            serial: self.serial()?,
        };
        let mut ids = [None; 128];
        for (slot, row) in ids.iter_mut().zip(page.rows()) {
            *slot = Some(row.id());
        }
        self.page = Some(CatalogPage {
            receipt,
            field: page.field(),
            registry: page.registry(),
            library: page.library_revision(),
            ids,
            len: page.rows().len(),
        });
        self.invalidate_display();
        Ok(receipt)
    }
    pub(super) fn input(
        &self,
        db: &Database,
        token: CaptureToken,
        owner: u64,
    ) -> Result<GroupCapture, LibraryError> {
        let c = self.capture(token, owner)?;
        db.group_capture_ready(c)?;
        Ok(c.clone())
    }
    pub(super) fn transfer(&mut self, token: CaptureToken) {
        debug_assert_eq!(self.capture.as_ref().map(|c| c.0), Some(token));
        self.capture = None;
        self.action_owned = true;
    }
    pub(super) fn action_retired(&mut self) {
        self.action_owned = false;
    }
    fn all_step(
        &mut self,
        db: &Database,
        owner: u64,
        token: ScopeToken,
        operation: u64,
        step: u64,
        cancel: bool,
    ) -> Result<Response, LibraryError> {
        let scope = self.scope(token, owner)?;
        let mut all = self.all.ok_or(CollectionError::Stale)?;
        if all.reconcile(operation, step, cancel)? {
            return Ok(Response::All {
                token,
                progress: all.progress,
            });
        }
        let result = (|| {
            db.check_group_source(&scope.source)?;
            if cancel {
                all.progress.phase = AllPhase::Cancelled;
                all.progress.inspected = 0;
            } else {
                let (after, n, count) =
                    db.group_all_step(scope, all.after, all.progress.checked)?;
                all.after = after;
                all.progress.inspected = n;
                all.progress.visited += n as u64;
                all.progress.applied += n as u64;
                all.progress.checked_count = count;
                if n < 128 {
                    all.progress.phase = AllPhase::Completed;
                }
            }
            Ok::<_, LibraryError>(())
        })();
        if let Err(e) = result {
            all.progress.phase = AllPhase::Failed;
            all.progress.inspected = 0;
            self.all = Some(all);
            self.invalidate_display();
            return Err(e);
        }
        all.progress.step = step;
        all.cancelled_step = cancel;
        self.all = Some(all);
        Ok(Response::All {
            token,
            progress: all.progress,
        })
    }
    pub(super) fn step(
        &mut self,
        db: &Database,
        owner: u64,
        request: Request,
    ) -> Result<Response, LibraryError> {
        if self.admission_failure.is_some() && !request.terminal() {
            return Err(LibraryError::RuntimeCleanup {
                primary: None,
                cleanup: None,
            });
        }
        let retire_all = matches!(&request, Request::RetireAll { .. });
        Ok(match request {
            Request::OpenScope {
                field,
                registry,
                registry_document,
                library_revision,
                catalog_epoch,
                order,
            } => {
                if self.scope.is_some() {
                    return Err(CollectionError::Busy.into());
                }
                let source = db.group_source(field, registry, library_revision, catalog_epoch)?;
                if !source.matches_document(&registry_document.0) {
                    return Err(CollectionError::Stale.into());
                }
                let scope = db.group_open_scope(source)?;
                let token = ScopeToken {
                    owner,
                    id: scope.id,
                    field,
                    registry,
                    library_revision,
                    catalog_epoch,
                    order,
                };
                self.scope = Some((token, scope));
                self.all = None;
                self.all_highwater = 0;
                self.invalidate_display();
                Response::Scope(token)
            }
            Request::ContinueScope(t) => {
                self.scope(t, owner)?;
                let progress = db.group_scope_step(&mut self.scope.as_mut().unwrap().1)?;
                Response::Progress {
                    inspected: progress.inspected,
                    complete: progress.complete,
                    count: progress.count,
                }
            }
            Request::Summary(t) => {
                let scope = self.scope(t, owner)?;
                db.check_group_source(&scope.source)?;
                let p = db.group_summary(scope.id)?;
                Response::Summary(Summary {
                    scope: t,
                    checked_count: p.checked,
                    total_count: p.complete.then_some(p.count),
                    all_pending: self.pending(),
                })
            }
            Request::BindPage {
                token,
                receipt,
                page_request,
                display_generation,
            } => {
                let scope = self.scope(token, owner)?;
                db.check_group_source(&scope.source)?;
                if self.pending() || page_request == 0 || display_generation == 0 {
                    return Err(CollectionError::Busy.into());
                }
                let page = self
                    .page
                    .as_ref()
                    .filter(|p| {
                        p.receipt == receipt
                            && receipt.owner == owner
                            && p.field == token.field
                            && p.registry == token.registry
                            && p.library == token.library_revision
                    })
                    .ok_or(CollectionError::Stale)?;
                let mut checks = [None; 128];
                let len = page.len;
                for (slot, id) in checks.iter_mut().zip(&page.ids[..len]) {
                    let group = id.unwrap();
                    *slot = Some(PageCheck {
                        group,
                        checked: db.group_point(scope, group)?,
                    });
                }
                let proof = DisplayProof {
                    scope: token,
                    page: receipt,
                    page_request,
                    display_generation,
                    publication: self.serial()?,
                };
                self.display = Some(proof);
                Response::PageChecks { proof, checks, len }
            }
            Request::Click { handle, checked } => {
                if self.pending() {
                    return Err(CollectionError::Busy.into());
                }
                db.group_click(self.handle(handle, owner)?, handle.group, checked)?;
                Response::Done
            }
            Request::BeginAll {
                token,
                operation,
                checked,
            } => {
                let scope = self.scope(token, owner)?;
                db.check_group_source(&scope.source)?;
                if let Some(all) = self.all
                    && all.progress.operation == operation
                {
                    if all.progress.checked != checked {
                        return Err(CollectionError::Stale.into());
                    }
                    return Ok(Response::All {
                        token,
                        progress: all.progress,
                    });
                }
                if operation == 0 || operation <= self.all_highwater {
                    return Err(CollectionError::Stale.into());
                }
                if self.pending() {
                    return Err(CollectionError::Busy.into());
                }
                let p = db.group_summary(scope.id)?;
                if !p.complete {
                    return Err(CollectionError::Busy.into());
                }
                let mut all = AllState::new(
                    operation,
                    checked,
                    p.checked,
                    Some(p.count),
                    AllPhase::Applying,
                );
                all.after = -1;
                self.all_highwater = operation;
                self.all = Some(all);
                Response::All {
                    token,
                    progress: all.progress,
                }
            }
            Request::ContinueAll {
                token,
                operation,
                step,
            } => self.all_step(db, owner, token, operation, step, false)?,
            Request::CancelAll {
                token,
                operation,
                step,
            } => self.all_step(db, owner, token, operation, step, true)?,
            Request::AllSummary { token, operation } | Request::RetireAll { token, operation } => {
                self.scope(token, owner)?;
                let all = self
                    .all
                    .as_mut()
                    .filter(|a| a.progress.operation == operation)
                    .ok_or(CollectionError::Stale)?;
                if retire_all {
                    if all.progress.phase.pending() {
                        return Err(CollectionError::Busy.into());
                    }
                    all.progress.phase = AllPhase::Retired;
                    all.progress.inspected = 0;
                }
                Response::All {
                    token,
                    progress: all.progress,
                }
            }
            Request::OpenCapture { token, kind } => {
                if self.capture.is_some() || self.action_owned || self.pending() {
                    return Err(CollectionError::Busy.into());
                }
                let scope = self.scope(token, owner)?;
                let single = match kind {
                    CaptureKind::Checked => None,
                    CaptureKind::SingleRow(h) => {
                        if h.display.scope != token {
                            return Err(CollectionError::Stale.into());
                        }
                        self.handle(h, owner)?;
                        Some(h.group)
                    }
                };
                let capture = db.group_open_capture(scope, single)?;
                let t = CaptureToken {
                    owner,
                    id: capture.id,
                    scope: token,
                };
                self.capture = Some((t, capture));
                Response::Capture(t)
            }
            Request::BuildCapture(t) => {
                self.capture(t, owner)?;
                let p = db.group_capture_step(&mut self.capture.as_mut().unwrap().1)?;
                Response::Progress {
                    inspected: p.inspected,
                    complete: p.complete,
                    count: p.count,
                }
            }
            Request::CaptureSummary(t) => {
                let c = self.capture(t, owner)?;
                db.check_group_source(&c.source)?;
                let p = db.group_summary(c.id)?;
                Response::Progress {
                    inspected: 0,
                    complete: p.complete,
                    count: p.count,
                }
            }
            Request::RetireCapture(t) => {
                self.capture(t, owner)?;
                db.group_retire_set(t.id)?;
                self.capture = None;
                Response::Done
            }
            Request::RetireScope(t) => {
                self.scope(t, owner)?;
                if let Some((capture, _)) = &self.capture {
                    db.group_retire_set(capture.id)?;
                    self.capture = None;
                }
                db.group_retire_set(t.id)?;
                self.scope = None;
                self.all = None;
                self.page = None;
                self.invalidate_display();
                Response::Done
            }
            Request::Reclaim => {
                let (removed, pending) = db.group_reclaim()?;
                Response::Reclaimed { removed, pending }
            }
        })
    }
}

#[cfg(test)]
#[path = "../../dev/tests/group_selection_worker.rs"]
mod tests;
