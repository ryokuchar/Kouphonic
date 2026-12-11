//! Bounded typed group checks on the original Application collection lane.
//! Rich rows and check bits remain in the separately charged GroupBrowser model.
use super::super::lifecycle::TerminalWake;
use kouphonic::{
    application::{ApplicationSnapshot, FieldActionProof, FieldDocumentSync},
    collections::{
        CollectionError,
        selection::{AllPhase, AllProgress},
    },
    library_fields::{FieldId, projection::RegistryStamp},
    query::GroupId,
    worker::collections::groups as g,
};
use std::{collections::VecDeque, sync::Arc};
const INTENT_LIMIT: usize = 256;
#[derive(Clone, Copy)]
enum CheckIntent {
    Point(g::CheckHandle, bool, Option<FieldActionProof>),
    All(bool, Option<FieldActionProof>),
}

/// Rust-issued identity, never a Slint integer or a recycled row ordinal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IntentId(pub(super) u64);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InteractionAction {
    Destination,
    Play,
    Shuffle,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupCaptureTarget {
    Checked,
    Row(g::CheckHandle),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GroupCaptureRequest {
    pub intent: IntentId,
    pub target: GroupCaptureTarget,
    pub action: InteractionAction,
}
#[derive(Clone, Copy)]
enum CaptureRequest {
    Legacy(i32),
    Explicit(GroupCaptureRequest),
}
impl CaptureRequest {
    fn explicit(self) -> Option<GroupCaptureRequest> {
        match self {
            Self::Explicit(request) => Some(request),
            Self::Legacy(_) => None,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupAdmission {
    Accepted,
    Busy,
    Stale,
    Unavailable,
}
/// Descriptor only. Selection owns retirement until the matching handoff.
pub struct PreparedGroupCapture {
    pub intent: IntentId,
    pub action: InteractionAction,
    pub token: g::CaptureToken,
}

/// Current exact compatible ACK, never a replacement action/gesture proof.
pub struct DocumentRenewal {
    pub scope: g::ScopeToken,
    pub registry: RegistryStamp,
    pub library: u64,
    pub old_ack: Arc<[u8]>,
    pub new_ack: Arc<[u8]>,
    pub sync_serial: u64,
    pub proof: FieldActionProof,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocumentRenewalDisposition {
    Applied,
    Deferred,
    Unchanged,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocumentRenewalError {
    Stale,
    Unavailable,
    InvalidDocument,
    Incompatible,
}
struct PendingDocument {
    scope: g::ScopeToken,
    ack: Arc<[u8]>,
    document: g::RegistryDocument,
    serial: u64,
}

#[derive(Clone)]
struct Wanted {
    field: FieldId,
    registry: RegistryStamp,
    library: u64,
    epoch: u64,
    document: g::RegistryDocument,
    acknowledged: Arc<[u8]>,
    document_serial: u64,
    event_proof: Option<FieldActionProof>,
    visit: u64,
}
#[derive(Clone, Copy)]
struct Page {
    receipt: g::CatalogPageReceipt,
    request: u64,
    display: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Open,
    Build,
    Summary,
    Bind,
    Click,
    BeginAll,
    All,
    CancelAll,
    RetireAll,
    Capture,
    CaptureBuild,
    CaptureRetire,
    ScopeRetire,
    Reclaim,
}
impl Phase {
    fn cleanup(self) -> bool {
        matches!(
            self,
            Self::CancelAll
                | Self::RetireAll
                | Self::CaptureRetire
                | Self::ScopeRetire
                | Self::Reclaim
        )
    }
}
#[derive(Default)]
pub struct Selection {
    wanted: Option<Wanted>,
    document_renewal: Option<PendingDocument>,
    scope: Option<g::ScopeToken>,
    building: bool,
    summary: Option<g::Summary>,
    summary_dirty: bool,
    page: Option<Page>,
    bind_dirty: bool,
    proof: Option<g::DisplayProof>,
    click: Option<(g::CheckHandle, bool)>,
    all_wanted: Option<bool>,
    all: Option<AllProgress>,
    all_cancel: bool,
    capture: Option<g::CaptureToken>,
    capture_ready: bool,
    capture_request: Option<CaptureRequest>,
    capture_retiring: bool,
    handoff: bool,
    leaving: bool,
    reclaim: bool,
    pending: Option<(u64, Phase)>,
    serial: u64,
    epoch: u64,
    operation: u64,
    publication: u64,
    halted: bool,
    cleanup_failed: bool,
    sql_unavailable: bool,
    intents: VecDeque<CheckIntent>,
    active_proof: Option<FieldActionProof>,
    rejected_open: Option<(FieldActionProof, FieldId, RegistryStamp, u64, u64)>,
    visit: u64,
    obsolete_open: bool,
    navigation_drain: bool,
    catalog_reserved: bool,
    catalog_deferred: bool,
    intended_all: Option<bool>,
    intended_count: Option<u64>,
    page_checks: Vec<(GroupId, bool)>,
    pub error: String,
}
impl Selection {
    fn invalidate(&mut self) {
        self.proof = None;
        if let Some(next) = self.publication.checked_add(1) {
            self.publication = next;
        } else {
            self.halted = true;
            self.cleanup_failed = true;
            self.error = "Group check publication exhausted; ownership preserved.".into();
        }
    }
    pub fn desire(
        &mut self,
        field: FieldId,
        registry: RegistryStamp,
        document: Arc<[u8]>,
        library: u64,
    ) -> Result<(), String> {
        if self
            .wanted
            .as_ref()
            .is_some_and(|w| w.field == field && w.registry == registry && w.library == library)
        {
            return Ok(());
        }
        self.leave();
        self.epoch = self
            .epoch
            .checked_add(1)
            .ok_or("Group scope identity exhausted")?;
        self.wanted = Some(Wanted {
            field,
            registry,
            library,
            epoch: self.epoch,
            document: g::RegistryDocument::new(document.clone()).map_err(|e| e.to_string())?,
            acknowledged: document,
            document_serial: 0,
            event_proof: None,
            visit: self.visit,
        });
        if self.scope.is_none() && self.pending.is_none() && !self.cleanup_failed {
            self.halted = false;
            self.error.clear();
        }
        Ok(())
    }
    pub fn desire_proved(
        &mut self,
        field: FieldId,
        registry: RegistryStamp,
        document: Arc<[u8]>,
        library: u64,
        proof: FieldActionProof,
        serial: u64,
    ) -> Result<(), String> {
        if self.rejected_open == Some((proof, field, registry, library, self.visit)) {
            return Ok(());
        }
        if self.scope.is_some_and(|s| {
            s.field != field || s.registry != registry || s.library_revision != library
        }) && !self.navigation_drain
        {
            self.navigate();
        }
        if self.scope.is_none() && self.pending.is_none() && !self.reclaim && !self.leaving {
            self.desire(field, registry, document, library)?;
            if let Some(wanted) = self.wanted.as_mut() {
                wanted.event_proof = Some(proof);
                wanted.document_serial = serial;
            }
        }
        Ok(())
    }
    /// Dispose only an unsubmitted view-read demand. Gesture proofs never change.
    pub fn reconcile_read_proof(&mut self, proof: FieldActionProof) {
        if self.document_renewal_target().is_none()
            && self
                .wanted
                .as_ref()
                .is_some_and(|w| w.event_proof != Some(proof))
        {
            if self.pending.is_some_and(|(_, phase)| phase == Phase::Open) {
                // Accepted/unknown Open still owns this exact Wanted until its
                // original reply. Retire any acquired token before replacement.
                self.obsolete_open = true;
            } else {
                self.wanted = None;
            }
        }
    }
    pub fn needs_read_demand(&self) -> bool {
        self.wanted.is_none()
            && self.scope.is_none()
            && self.pending.is_none()
            && !self.reclaim
            && !self.leaving
            && !self.halted
    }
    pub fn navigate(&mut self) {
        self.visit = self
            .visit
            .checked_add(1)
            .expect("Group visit identity exhausted");
        self.wanted = None;
        self.document_renewal = None;
        self.navigation_drain = true;
        self.catalog_deferred = false;
        // Original page/proof and FIFO remain internal until their drain.
        self.capture_retiring = true;
    }
    /// An absent/unready view is not Close. Preserve the already admitted FIFO
    /// and original scope while revoking visible authority exactly once.
    pub fn suspend_view(&mut self) {
        if !self.navigation_drain
            && !self.leaving
            && !self.halted
            && !self.sql_unavailable
            && (self.scope.is_some()
                || self.wanted.is_some()
                || self.pending.is_some()
                || self.selection_pending())
        {
            self.navigate();
        }
    }
    pub fn selection_pending(&self) -> bool {
        !self.intents.is_empty()
            || self.click.is_some()
            || self.all_wanted.is_some()
            || self.all.is_some()
    }
    pub fn catalog_may_start(&mut self) -> bool {
        if self.selection_pending() {
            self.catalog_deferred = true;
            return false;
        }
        if self.navigation_drain || self.leaving || self.pending.is_some() {
            self.catalog_deferred = true;
            return false;
        }
        self.catalog_deferred = false;
        self.catalog_reserved = true;
        true
    }
    pub fn catalog_deferred(&self) -> bool {
        self.catalog_deferred
    }
    pub fn pending_open(&self, local: u64) -> bool {
        self.pending == Some((local, Phase::Open))
    }
    pub fn input_ready(&self) -> bool {
        !self.leaving
            && !self.navigation_drain
            && !self.catalog_reserved
            && !self.catalog_deferred
            && !self.halted
            && !self.sql_unavailable
            && !self.building
            && self.scope.is_some()
            && self.proof.is_some()
            && self.intents.len() < INTENT_LIMIT
            && self.capture_request.is_none()
            && !self.handoff
    }
    pub fn intended_all(&self) -> Option<bool> {
        self.intended_all
    }
    pub fn next_proved(&mut self) -> Option<(u64, g::Request, Option<FieldActionProof>)> {
        let (local, request) = self.next()?;
        let proof = if matches!(request, g::Request::OpenScope { .. }) {
            self.wanted.as_ref().and_then(|w| w.event_proof)
        } else {
            self.active_proof
        };
        Some((local, request, proof))
    }
    pub fn leave(&mut self) {
        self.intents.clear();
        self.navigation_drain = false;
        self.intended_all = None;
        self.intended_count = None;
        self.page_checks.clear();
        self.catalog_deferred = false;
        self.catalog_reserved = false;
        self.wanted = None;
        self.document_renewal = None;
        self.leaving = true;
        self.invalidate();
        self.page = None;
        self.click = None;
        self.all_wanted = None;
        self.capture_request = None;
        self.capture_retiring = true;
        self.all_cancel = true;
        if !self.cleanup_failed {
            self.halted = false;
        }
    }
    pub fn page(&mut self, receipt: g::CatalogPageReceipt, request: u64, display: u64) {
        self.page = Some(Page {
            receipt,
            request,
            display,
        });
        self.bind_dirty = true;
        self.invalidate();
    }
    pub fn page_loading(&mut self) {
        self.catalog_reserved = true;
        self.page = None;
        self.bind_dirty = false;
        self.invalidate();
    }
    pub fn needs_catalog(&self) -> bool {
        self.scope.is_some()
            && self.page.is_none()
            && !self.leaving
            && !self.halted
            && !self.building
    }
    #[cfg(test)]
    pub fn scope(&self) -> Option<g::ScopeToken> {
        self.scope
    }
    /// A document witness for this exact live scope, never a retiring token
    /// paired with the replacement wanted visit. Cleanup retains scope() until
    /// its original reply; it supplies no document-renewal authority meanwhile.
    pub fn document_renewal_target(&self) -> Option<(g::ScopeToken, Arc<[u8]>, u64)> {
        if self.leaving || self.navigation_drain {
            return None;
        }
        let scope = self.scope?;
        let wanted = self.wanted.as_ref()?;
        if wanted.field != scope.field
            || wanted.registry != scope.registry
            || wanted.library != scope.library_revision
            || wanted.epoch != scope.catalog_epoch
        {
            return None;
        }
        let (ack, serial) = self.acknowledged_document()?;
        Some((scope, ack, serial))
    }
    /// Latest validated ACK witness, including one deferred compatible renewal.
    /// This exposes no FieldActionProof and grants no fresh request authority.
    pub fn acknowledged_document(&self) -> Option<(Arc<[u8]>, u64)> {
        if let Some(p) = &self.document_renewal {
            return Some((p.ack.clone(), p.serial));
        }
        self.wanted
            .as_ref()
            .map(|w| (w.acknowledged.clone(), w.document_serial))
    }
    pub fn renew_document(
        &mut self,
        renewal: DocumentRenewal,
        snapshot: &ApplicationSnapshot,
    ) -> Result<DocumentRenewalDisposition, DocumentRenewalError> {
        use DocumentRenewalError as E;
        if self.leaving || self.halted || self.sql_unavailable || self.cleanup_failed {
            return Err(E::Unavailable);
        }
        let wanted = self.wanted.as_ref().ok_or(E::Stale)?;
        if self.scope != Some(renewal.scope)
            || wanted.field != renewal.scope.field
            || wanted.registry != renewal.registry
            || renewal.scope.registry != renewal.registry
            || wanted.library != renewal.library
            || renewal.scope.library_revision != renewal.library
            || wanted.epoch != renewal.scope.catalog_epoch
            || snapshot.database_generation != renewal.library
            || snapshot.fields.stamp != Some(renewal.registry)
        {
            return Err(E::Stale);
        }
        if !snapshot.fields.actions_current()
            || snapshot.fields.action_proof() != Some(renewal.proof)
            || snapshot.fields.document_sync
                != (FieldDocumentSync::Synced {
                    serial: renewal.sync_serial,
                })
            || snapshot.fields.registry_document.as_deref() != Some(renewal.new_ack.as_ref())
            || renewal.sync_serial == 0
        {
            return Err(E::Unavailable);
        }
        let (current, serial) = self.acknowledged_document().ok_or(E::Stale)?;
        if renewal.sync_serial == serial && renewal.new_ack.as_ref() == current.as_ref() {
            return Ok(DocumentRenewalDisposition::Unchanged);
        }
        if renewal.sync_serial <= serial || renewal.old_ack.as_ref() != current.as_ref() {
            return Err(E::Stale);
        }
        // Same canonical validator primitives as the M source contract. The
        // library's database helper is crate-private to its separate binary.
        let metadata = |raw: &[u8]| -> Result<kouphonic::settings::MetadataSettings, E> {
            if raw.is_empty() || raw.len() > kouphonic::settings::MAX_SETTINGS_BYTES {
                return Err(E::InvalidDocument);
            }
            let settings: kouphonic::settings::Settings =
                serde_json::from_slice(raw).map_err(|_| E::InvalidDocument)?;
            if kouphonic::settings::serialized_settings(&settings)
                .map_err(|_| E::InvalidDocument)?
                != raw
            {
                return Err(E::InvalidDocument);
            }
            settings
                .metadata
                .normalized()
                .map_err(|_| E::InvalidDocument)
        };
        if !metadata(&renewal.old_ack)?.selection_compatible(&metadata(&renewal.new_ack)?) {
            return Err(E::Incompatible);
        }
        let document =
            g::RegistryDocument::new(renewal.new_ack.clone()).map_err(|_| E::InvalidDocument)?;
        self.document_renewal = Some(PendingDocument {
            scope: renewal.scope,
            ack: renewal.new_ack,
            document,
            serial: renewal.sync_serial,
        });
        if self.pending.is_some() {
            Ok(DocumentRenewalDisposition::Deferred)
        } else {
            self.apply_document_renewal();
            Ok(DocumentRenewalDisposition::Applied)
        }
    }
    fn apply_document_renewal(&mut self) {
        if self.pending.is_some() || self.leaving {
            return;
        }
        let Some(renewal) = self.document_renewal.take() else {
            return;
        };
        if self.scope != Some(renewal.scope) {
            return;
        }
        if let Some(wanted) = self.wanted.as_mut().filter(|w| {
            w.epoch == renewal.scope.catalog_epoch
                && w.registry == renewal.scope.registry
                && w.library == renewal.scope.library_revision
        }) {
            wanted.document = renewal.document;
            wanted.acknowledged = renewal.ack;
            wanted.document_serial = renewal.serial;
        }
    }
    pub fn proof(&self) -> Option<g::DisplayProof> {
        self.proof.filter(|_| {
            !self.leaving && !self.navigation_drain && !self.catalog_reserved && !self.halted
        })
    }
    pub fn display_key(&self) -> String {
        if self.proof().is_some() {
            format!("gc:{}:{}", self.epoch, self.publication)
        } else {
            String::new()
        }
    }
    pub fn ready(&self) -> bool {
        !self.leaving
            && !self.navigation_drain
            && !self.selection_pending()
            && !self.halted
            && !self.building
            && self.pending.is_none()
            && self.scope.is_some()
            && self
                .summary
                .is_some_and(|s| s.total_count.is_some() && !s.all_pending)
            && !self.summary_dirty
            && self.all.is_none()
            && self.all_wanted.is_none()
    }
    pub fn checked(&self) -> u64 {
        self.summary.map_or(0, |s| s.checked_count)
    }
    pub fn displayed_checked(&self) -> u64 {
        self.intended_count.unwrap_or_else(|| self.checked())
    }
    pub fn can_prepare(&self) -> bool {
        self.ready()
            && self.checked() > 0
            && self.capture.is_none()
            && self.capture_request.is_none()
            && !self.handoff
    }
    pub fn total(&self) -> Option<u64> {
        self.summary.and_then(|s| s.total_count)
    }
    pub fn selecting(&self) -> bool {
        self.all_wanted.is_some() || self.all.is_some_and(|a| a.phase.pending())
            || self.intents.iter().any(|intent| matches!(intent, CheckIntent::All(..)))
    }
    #[cfg(test)]
    pub fn check(
        &mut self,
        group: GroupId,
        proof: g::DisplayProof,
        checked: bool,
    ) -> Result<(), String> {
        self.check_proved(group, proof, checked, None)
    }
    pub fn check_proved(
        &mut self,
        group: GroupId,
        proof: g::DisplayProof,
        checked: bool,
        document: Option<FieldActionProof>,
    ) -> Result<(), String> {
        if !self.input_ready() || self.proof != Some(proof) {
            return Err("Group checkbox input is not current or its intent buffer is full.".into());
        }
        let old = self
            .page_checks
            .iter()
            .find(|r| r.0 == group)
            .map(|r| r.1)
            .ok_or("Group checkbox value is unknown")?;
        let count = self.displayed_checked();
        self.intended_count = Some(if old == checked {
            count
        } else if checked {
            count
                .checked_add(1)
                .ok_or("Group intended count exhausted")?
        } else {
            count
                .checked_sub(1)
                .ok_or("Group intended count is inconsistent")?
        });
        if let Some(row) = self.page_checks.iter_mut().find(|r| r.0 == group) {
            row.1 = checked;
        }
        self.intended_all = None;
        let handle = g::CheckHandle {
            display: proof,
            group,
        };
        if let Some(CheckIntent::Point(old, value, old_proof)) = self.intents.back_mut()
            && *old == handle
            && *old_proof == document
        {
            *value = checked;
            return Ok(());
        }
        self.intents
            .push_back(CheckIntent::Point(handle, checked, document));
        Ok(())
    }
    #[cfg(test)]
    pub fn select_all(&mut self, checked: bool) -> Result<(), String> {
        self.select_all_proved(checked, None)
    }
    pub fn select_all_proved(
        &mut self,
        checked: bool,
        document: Option<FieldActionProof>,
    ) -> Result<(), String> {
        if !self.input_ready() {
            return Err(
                "Group selection input is not current or its intent buffer is full.".into(),
            );
        }
        if (self.all.is_some() || self.all_wanted.is_some())
            && self
                .intents
                .iter()
                .all(|i| matches!(i, CheckIntent::All(..)))
        {
            self.all_cancel = true;
        }
        self.intents.push_back(CheckIntent::All(checked, document));
        self.intended_all = Some(checked);
        self.intended_count = self.total().map(|total| if checked { total } else { 0 });
        for row in &mut self.page_checks {
            row.1 = checked;
        }
        Ok(())
    }
    pub fn prepare(&mut self, action: i32) -> Result<(), String> {
        if !(0..=3).contains(&action)
            || !self.ready()
            || self.checked() == 0
            || self.capture.is_some()
            || self.capture_request.is_some()
            || self.handoff
        {
            return Err("The checked groups are not ready for another action.".into());
        }
        self.capture_request = Some(CaptureRequest::Legacy(action));
        self.capture_retiring = false;
        self.capture_ready = false;
        Ok(())
    }
    /// Row captures depend on a current bound page, never checked count.
    /// Busy is known nonadmission: no SQL request or capture was issued here.
    pub fn prepare_capture(&mut self, request: GroupCaptureRequest) -> GroupAdmission {
        if self.leaving || self.halted || self.cleanup_failed || self.sql_unavailable {
            return GroupAdmission::Unavailable;
        }
        if self.capture.is_some() || self.capture_request.is_some() || self.handoff || self.reclaim
        {
            return GroupAdmission::Busy;
        }
        if !self.ready() || self.click.is_some() || self.bind_dirty {
            return GroupAdmission::Busy;
        }
        match request.target {
            GroupCaptureTarget::Checked if self.checked() == 0 => return GroupAdmission::Stale,
            GroupCaptureTarget::Row(handle) if self.proof() != Some(handle.display) => {
                return GroupAdmission::Stale;
            }
            _ => (),
        }
        self.capture_request = Some(CaptureRequest::Explicit(request));
        self.capture_retiring = false;
        self.capture_ready = false;
        // Freeze checked intent before another frontend check can overtake its
        // original OpenCapture. Row retains its already-captured SQL handle.
        self.invalidate();
        GroupAdmission::Accepted
    }
    pub fn prepared_capture(&self) -> Option<PreparedGroupCapture> {
        if self.leaving || !self.capture_ready || self.capture_retiring || self.halted {
            return None;
        }
        let request = self.capture_request?.explicit()?;
        Some(PreparedGroupCapture {
            intent: request.intent,
            action: request.action,
            token: self.capture?,
        })
    }
    pub fn owns_intent_capture(&self, intent: IntentId, token: g::CaptureToken) -> bool {
        self.capture_request
            .and_then(CaptureRequest::explicit)
            .is_some_and(|r| r.intent == intent)
            && self.owns_capture(token)
    }
    pub fn handoff_capture(
        &mut self,
        intent: IntentId,
        token: g::CaptureToken,
    ) -> Result<(), String> {
        if !self.owns_intent_capture(intent, token) {
            return Err("Group capture intent changed".into());
        }
        self.handoff(token)
    }
    pub fn dismiss_intent(&mut self, intent: IntentId) {
        if self
            .capture_request
            .and_then(CaptureRequest::explicit)
            .is_some_and(|r| r.intent == intent)
        {
            self.dismiss_capture();
        }
    }
    /// Includes original pending capture and reclaim, not just visible readiness.
    pub fn capture_idle(&self) -> bool {
        self.capture.is_none()
            && self.capture_request.is_none()
            && !self.handoff
            && !self.reclaim
            && !self.pending.is_some_and(|(_, p)| {
                matches!(
                    p,
                    Phase::Capture | Phase::CaptureBuild | Phase::CaptureRetire
                )
            })
            && !self.cleanup_failed
    }
    pub fn capture_available(&self) -> bool {
        !self.leaving && !self.halted && !self.cleanup_failed && !self.sql_unavailable
    }
    /// Reclaim without a retained capture may finish while a new row waits.
    pub fn capture_owned(&self) -> bool {
        self.capture.is_some()
            || self.capture_request.is_some()
            || self.handoff
            || self.cleanup_failed
            || self.pending.is_some_and(|(_, p)| {
                matches!(
                    p,
                    Phase::Capture | Phase::CaptureBuild | Phase::CaptureRetire
                )
            })
    }
    pub fn prepared(&self) -> Option<(g::CaptureToken, i32)> {
        let CaptureRequest::Legacy(action) = self.capture_request? else {
            return None;
        };
        (!self.leaving && self.capture_ready && !self.capture_retiring && !self.halted)
            .then(|| Some((self.capture?, action)))
            .flatten()
    }
    /// Driver receives the original token; keep its scope until real admission
    /// or that Driver's actual capture retirement is observed.
    pub fn handoff(&mut self, token: g::CaptureToken) -> Result<(), String> {
        if self.capture != Some(token) || !self.capture_ready {
            return Err("Group capture changed".into());
        }
        self.capture = None;
        self.capture_request = None;
        self.capture_ready = false;
        self.handoff = true;
        Ok(())
    }
    pub fn handoff_finished(&mut self) {
        self.handoff = false;
    }
    pub fn action_retired(&mut self) {
        self.handoff = false;
        self.reclaim = true;
    }
    pub fn dismiss_capture(&mut self) {
        self.capture_request = None;
        self.capture_retiring = true;
    }
    pub fn owns_capture(&self, token: g::CaptureToken) -> bool {
        self.capture == Some(token) && self.capture_ready && !self.capture_retiring && !self.leaving
    }
    pub fn close_ready(&self) -> bool {
        self.pending.is_none()
            && self.scope.is_none()
            && self.capture.is_none()
            && !self.handoff
            && !self.reclaim
            && !self.cleanup_failed
    }
    pub fn blocked(&self) -> Option<&str> {
        (self.halted && !self.close_ready()).then_some(self.error.as_str())
    }
    pub fn terminal_wakeup(&mut self, wake: TerminalWake) {
        if wake == TerminalWake::SqlUnavailable {
            self.sql_unavailable = true;
            self.halted = !self.close_ready();
            if self.halted && self.error.is_empty() {
                self.error = "SQL unavailable; original group ownership is preserved.".into();
            }
        }
        // No Playlist rollback proof is inferred for Groups. Unknown or failed
        // cleanup retains ownership; ordinary progress/Retry cannot unlock it.
    }
    pub fn retry_read(&mut self) {
        if self.pending.is_none() && !self.cleanup_failed && !self.sql_unavailable {
            self.rejected_open = None;
            let wanted = self.wanted.clone();
            self.leave();
            self.wanted = wanted;
            self.halted = false;
            self.error.clear();
        }
    }
    pub fn protocol_failure(&mut self, message: &str) {
        self.invalidate();
        self.halted = true;
        self.cleanup_failed = true;
        self.error = kouphonic::library_fields::projection::cell_text(message, 2048);
    }
    pub fn next(&mut self) -> Option<(u64, g::Request)> {
        if self.pending.is_some() || self.halted || self.sql_unavailable {
            return None;
        }
        if self.navigation_drain && !self.selection_pending() {
            self.navigation_drain = false;
            self.leaving = true;
            self.invalidate();
            self.page = None;
        }
        if !self.leaving
            && self.click.is_none()
            && self.all.is_none()
            && self.all_wanted.is_none()
            && let Some(intent) = self.intents.pop_front()
        {
            match intent {
                CheckIntent::Point(handle, checked, proof) => {
                    self.click = Some((handle, checked));
                    self.active_proof = proof;
                }
                CheckIntent::All(checked, proof) => {
                    self.all_wanted = Some(checked);
                    self.active_proof = proof;
                }
            }
        }
        let (phase, request) = if self.leaving {
            if self.handoff {
                return None;
            }
            if let Some(capture) = self.capture {
                (Phase::CaptureRetire, g::Request::RetireCapture(capture))
            } else if let Some(scope) = self.scope {
                (Phase::ScopeRetire, g::Request::RetireScope(scope))
            } else if self.reclaim {
                (Phase::Reclaim, g::Request::Reclaim)
            } else {
                self.leaving = false;
                self.capture_retiring = false;
                self.all_cancel = false;
                self.summary = None;
                self.all = None;
                self.building = false;
                return self.next();
            }
        } else if self.reclaim {
            (Phase::Reclaim, g::Request::Reclaim)
        } else if let Some(token) = self.scope {
            if self.capture_retiring && self.capture.is_some() {
                (
                    Phase::CaptureRetire,
                    g::Request::RetireCapture(self.capture?),
                )
            } else if self.building {
                (Phase::Build, g::Request::ContinueScope(token))
            } else if let Some(all) = self.all {
                if all.phase.pending() {
                    let Some(step) = all.step.checked_add(1) else {
                        self.protocol_failure("Group all step exhausted");
                        return None;
                    };
                    if self.all_cancel {
                        (
                            Phase::CancelAll,
                            g::Request::CancelAll {
                                token,
                                operation: all.operation,
                                step,
                            },
                        )
                    } else {
                        (
                            Phase::All,
                            g::Request::ContinueAll {
                                token,
                                operation: all.operation,
                                step,
                            },
                        )
                    }
                } else {
                    (
                        Phase::RetireAll,
                        g::Request::RetireAll {
                            token,
                            operation: all.operation,
                        },
                    )
                }
            } else if let Some(checked) = self.all_wanted {
                let Some(operation) = self.operation.checked_add(1) else {
                    self.protocol_failure("Group operation identity exhausted");
                    return None;
                };
                self.operation = operation;
                (
                    Phase::BeginAll,
                    g::Request::BeginAll {
                        token,
                        operation: self.operation,
                        checked,
                    },
                )
            } else if let Some((handle, checked)) = self.click {
                (Phase::Click, g::Request::Click { handle, checked })
            } else if self.summary_dirty {
                (Phase::Summary, g::Request::Summary(token))
            } else if self.capture_request.is_some() && self.capture.is_none() {
                let kind = match self
                    .capture_request
                    .and_then(CaptureRequest::explicit)
                    .map(|r| r.target)
                {
                    Some(GroupCaptureTarget::Row(handle)) => g::CaptureKind::SingleRow(handle),
                    _ => g::CaptureKind::Checked,
                };
                (Phase::Capture, g::Request::OpenCapture { token, kind })
            } else if !self.capture_ready && self.capture.is_some() {
                (Phase::CaptureBuild, g::Request::BuildCapture(self.capture?))
            } else if self.bind_dirty {
                let page = self.page?;
                (
                    Phase::Bind,
                    g::Request::BindPage {
                        token,
                        receipt: page.receipt,
                        page_request: page.request,
                        display_generation: page.display,
                    },
                )
            } else {
                return None;
            }
        } else {
            let w = self.wanted.as_ref()?;
            self.error.clear();
            (
                Phase::Open,
                g::Request::OpenScope {
                    field: w.field,
                    registry: w.registry,
                    registry_document: w.document.clone(),
                    library_revision: w.library,
                    catalog_epoch: w.epoch,
                    order: g::CatalogOrder::MissingFoldedAscV1,
                },
            )
        };
        let Some(serial) = self.serial.checked_add(1) else {
            self.protocol_failure("Group request identity exhausted");
            return None;
        };
        self.serial = serial;
        if !matches!(
            phase,
            Phase::Click
                | Phase::BeginAll
                | Phase::All
                | Phase::CancelAll
                | Phase::RetireAll
                | Phase::Summary
        ) {
            self.invalidate();
        }
        self.pending = Some((self.serial, phase));
        Some((self.serial, request))
    }
    pub fn not_admitted(&mut self, local: u64) {
        if self.pending.is_some_and(|p| p.0 == local) {
            let phase = self.pending.take().unwrap().1;
            if phase == Phase::Open {
                self.rejected_open = self.wanted.as_ref().and_then(|w| {
                    w.event_proof
                        .map(|proof| (proof, w.field, w.registry, w.library, w.visit))
                });
                self.wanted = None;
                self.obsolete_open = false;
            }
            if matches!(phase, Phase::Click | Phase::BeginAll) {
                self.intents.clear();
                self.click = None;
                self.all_wanted = None;
                self.intended_all = None;
                self.error =
                    "Selection intents were not admitted because their original authority changed."
                        .into();
                self.navigation_drain = true;
            }
            self.apply_document_renewal();
        }
    }
    pub fn accept(&mut self, local: u64, response: &g::Response) -> Result<bool, String> {
        let Some((expected, phase)) = self.pending else {
            return Err("No group request owns this reply".into());
        };
        if expected != local {
            return Err("Group reply ticket mismatch".into());
        }
        self.pending = None;
        let mut page = false;
        match (phase, response) {
            (Phase::Open, g::Response::Scope(token)) => {
                self.scope = Some(*token);
                self.building = true;
                self.summary_dirty = true;
                if self.obsolete_open {
                    self.obsolete_open = false;
                    self.wanted = None;
                    self.navigation_drain = true;
                }
            }
            (Phase::Build, g::Response::Progress { complete, .. }) => {
                self.building = !*complete;
                self.summary_dirty = true;
            }
            (Phase::Summary, g::Response::Summary(summary))
                if self.scope == Some(summary.scope) =>
            {
                self.summary = Some(*summary);
                self.summary_dirty = false;
                if !self.selection_pending() {
                    self.intended_all = None;
                    self.intended_count = None;
                }
            }
            (Phase::Bind, g::Response::PageChecks { proof, len, checks }) if *len <= 128 => {
                if !self.leaving
                    && self.page.is_some_and(|p| {
                        p.request == proof.page_request && p.display == proof.display_generation
                    })
                {
                    self.invalidate();
                    self.proof = Some(*proof);
                    self.page_checks = checks[..*len]
                        .iter()
                        .filter_map(|r| r.map(|r| (r.group, r.checked)))
                        .collect();
                    self.catalog_reserved = false;
                    self.bind_dirty = false;
                    self.error.clear();
                    page = true;
                }
            }
            (Phase::Click, g::Response::Done) => {
                self.click = None;
                self.summary_dirty = true;
            }
            (
                Phase::BeginAll | Phase::All | Phase::CancelAll,
                g::Response::All { token, progress },
            ) if self.scope == Some(*token) && progress.operation == self.operation => {
                self.all = Some(*progress);
                self.all_wanted = None;
                self.summary_dirty = true;
            }
            (Phase::RetireAll, g::Response::All { token, progress })
                if self.scope == Some(*token)
                    && progress.operation == self.operation
                    && progress.phase == AllPhase::Retired =>
            {
                self.all = None;
                self.all_cancel = false;
                self.summary_dirty = true;
            }
            (Phase::Capture, g::Response::Capture(token)) => {
                self.capture = Some(*token);
                self.capture_ready = false;
            }
            (Phase::CaptureBuild, g::Response::Progress { complete, .. }) => {
                self.capture_ready = *complete;
            }
            (Phase::CaptureRetire, g::Response::Done) => {
                self.capture = None;
                self.capture_ready = false;
                self.capture_request = None;
                self.capture_retiring = false;
                self.reclaim = true;
            }
            (Phase::ScopeRetire, g::Response::Done) => {
                self.scope = None;
                self.summary = None;
                self.all = None;
                self.building = false;
                self.reclaim = true;
            }
            (Phase::Reclaim, g::Response::Reclaimed { removed, pending }) if *removed <= 128 => {
                self.reclaim = *pending;
                // Capture/cleanup requests revoke the old display proof while
                // retaining its page. Only completed original cleanup may
                // request a fresh SQL binding; page/count retention alone is
                // never authority to revive the old checked/input projection.
                if !*pending && !self.leaving && !self.navigation_drain && self.page.is_some() {
                    self.bind_dirty = true;
                }
            }
            _ => {
                self.halted = true;
                self.cleanup_failed = true;
                self.error = "Unexpected group reply; original ownership is preserved.".into();
                return Err(self.error.clone());
            }
        }
        self.apply_document_renewal();
        Ok(page)
    }
    pub fn failed(&mut self, local: u64, message: &str, policy: Option<CollectionError>) -> bool {
        let Some((expected, phase)) = self.pending else {
            return false;
        };
        if expected != local {
            return false;
        }
        self.pending = None;
        self.intents.clear();
        self.intended_all = None;
        self.apply_document_renewal();
        self.invalidate();
        self.click = None;
        self.all_wanted = None;
        if !self.leaving || phase.cleanup() {
            self.error = kouphonic::library_fields::projection::cell_text(message, 2048);
        }
        if phase.cleanup() {
            self.cleanup_failed = true;
            self.halted = true;
        } else if self.leaving { /* Drain known tokens after obsolete normal failure. */
        } else if phase == Phase::Bind && policy == Some(CollectionError::Stale) {
            self.page = None;
            self.bind_dirty = false;
            self.error.clear(); // root requests one fresh actual page
        } else if matches!(phase, Phase::Open | Phase::Build | Phase::Summary)
            && policy == Some(CollectionError::Stale)
        {
            let wanted = self.wanted.clone();
            self.leave();
            self.rejected_open = wanted.and_then(|w| {
                w.event_proof
                    .map(|proof| (proof, w.field, w.registry, w.library, w.visit))
            });
            self.obsolete_open = false;
            self.error.clear();
        } else {
            self.halted = true;
        }
        true
    }
    pub fn failure_current(&self, local: u64) -> bool {
        self.pending
            .is_some_and(|(id, phase)| id == local && (!self.leaving || phase.cleanup()))
    }
    pub fn failure_is_read(&self, local: u64) -> bool {
        self.pending.is_some_and(|(id, phase)| {
            id == local
                && matches!(
                    phase,
                    Phase::Open | Phase::Build | Phase::Summary | Phase::Bind
                )
        })
    }
}
