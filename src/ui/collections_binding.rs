//! Production collection composition. Application alone consumes LibraryWorker replies.
#[cfg(feature = "row-input-diagnostics")]
use kouphonic::collections::navigation_timing as nt;
use super::library_intent::table_actions::{
    Action, KeyboardAction, KeyboardContext, KeyboardContinuation, KeyboardProgress,
    KeyboardTarget, PressIntent,
};
use super::{
    ContinuousListModel, ContinuousModel, MainWindow, PlaylistAction, PlaylistDialogKind,
    PlaylistRow, PlaylistSubmission,
};
use super::{
    artwork_session::Session,
    collection_actions::{
        ActionEffect, Driver, EffectTarget, Input, PublicationEffect, ServiceReadiness,
    },
    collection_display::{CatalogPager, DenseDisplay},
    lifecycle::{TerminalDisposition, TerminalRecovery, TerminalWake},
    playlist_controller::{DeleteStep, Deletion, Selection},
    queue_binding::{self, Destination},
    queue_display::QueueDisplay,
    table_binding::{self, Binding as TableBinding, Visible},
};
use kouphonic::{
    application::{
        Application, ApplicationSnapshot, ApplicationState, CollectionClient as Client,
        CollectionCompletion, CollectionContinuationDelivery, CollectionContinuationSubscription,
        CollectionControl, CollectionLease, CollectionPayload as Payload, CollectionRow,
        FieldActionProof, PreparationIntent, PreparedDestination, QueueCommand, QueueOutcome,
        QueueTicket, RowTicket,
    },
    collections::{
        CollectionId, CollectionName, CollectionStamp, PlaylistId, playlists::PlaylistOrder,
        selection::MemberOrder,
    },
    page::PageStamp,
    query::{Direction, Query, SortColumn, TrackId},
    worker::collections::{self as w, groups as g, playlists as p, selection as s},
};
use slint::{ComponentHandle, Model, ModelRc};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};

#[derive(Clone, Copy)]
#[cfg_attr(test, derive(Debug))]
enum Route {
    ValueGroup(field_integration::ValueVisit),
    Groups(u64),
    FieldDisplay(u64),
    FieldCatalog(super::field_groups_ui::CatalogStamp),
    Table(u64, Option<(TrackId, bool)>),
    Summary(s::ScopeStamp),
    Point(s::ScopeStamp, TrackId),
    Dense(u64),
    QueueDisplay(u64),
    Catalog(u64, bool),
    Selection(u64),
    Deletion(u64),
    Action(u64),
    Mutation(i32),
    DetailSummary(CollectionId, u64),
    Count(u64, u64),
    MemberCount(CollectionStamp, u64),
    StageCapture,
    StageBuild,
    StageRetire,
}
struct Pending {
    client: Client,
    local: u64,
    route: Route,
    request: Option<w::Request>,
    // Captured when the request's intent was created; never renewed at dispatch.
    field_proof: Option<FieldActionProof>,
    dialog_opening: Option<u64>,
}
struct ControlPending {
    local: u64,
    original: u64,
    control: Option<CollectionControl>,
}
type PlaylistModel = super::field_groups_ui::overview_projection::OverviewModel<
    PlaylistRow,
    Option<CollectionLease>,
>;
impl super::field_groups_ui::overview_projection::OverviewRow for PlaylistRow {
    fn same_identity(&self, other: &Self) -> bool {
        self.token == other.token && self.name == other.name
    }
}
#[derive(Clone)]
enum Source {
    Groups {
        capture: g::CaptureToken,
    },
    Track {
        capture: s::CaptureToken,
        serial: u64,
    },
    Playlists {
        capture: p::CaptureToken,
    },
}
#[derive(Clone)]
enum Dialog {
    CapturedDestination(u64),
    Create,
    Rename(CollectionStamp),
    Destination(u64),
    Delete(String),
}
struct DetailDeleteIntent {
    stamp: CollectionStamp,
    name: Arc<str>,
    epoch: u64,
    scope_epoch: u64,
    table_scope: String,
}
struct DetailDeleteCaption {
    stamp: CollectionStamp,
    name: Arc<str>,
}
struct Staging {
    action: PlaylistAction,
    scope: p::ScopeToken,
    kind: p::CaptureKind,
    capture: Option<p::CaptureToken>,
    ready: bool,
    retiring: bool,
    halted: bool,
    unresolved_capture: bool,
    error: Option<String>,
    recovery: TerminalRecovery,
}

enum KeyboardAdmission {
    Select(RowTicket),
    Activate {
        intent: PreparationIntent,
        document: Option<FieldActionProof>,
    },
    DeferredPlay {
        document: FieldActionProof,
        epoch: u64,
    },
}
/// No SQL token was acquired by an unsubmitted cold key. Keep its original
/// affine command until Application acknowledges the exact returned grant.
struct KeyboardRetirement {
    ticket: QueueTicket,
    command: Option<Box<QueueCommand>>,
    error: Option<String>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum ReleaseOwner {
    Action,
    Deletion,
    Staging,
    Artwork,
    Keyboard,
}
type ScopeSpec = (u64, u64, i32, i32, bool);
// One constructor owner for logical/header and retained-width credentials.
// Strings expose identity to Slint; sibling consumers receive immutable proofs.
#[derive(Clone)]
pub(super) struct CellBasis {
    scope: s::ScopeStamp,
    projection: kouphonic::library_fields::projection::ProjectionStamp,
    query: Query,
    order: MemberOrder,
}
impl CellBasis {
    pub(super) fn scope(&self) -> s::ScopeStamp {
        self.scope
    }
    pub(super) fn projection(&self) -> kouphonic::library_fields::projection::ProjectionStamp {
        self.projection
    }
    pub(super) fn order(&self) -> MemberOrder {
        self.order
    }
}
#[derive(Clone)]
pub(super) struct HeaderProof {
    key: String,
    basis: CellBasis,
    registry: Arc<kouphonic::library_fields::FieldRegistry>,
    document: Arc<[u8]>,
    section: i32,
    query_generation: u64,
    action_document: FieldActionProof,
}
impl HeaderProof {
    pub(super) fn key(&self) -> &str {
        &self.key
    }
    pub(super) fn scope(&self) -> s::ScopeStamp {
        self.basis.scope
    }
    pub(super) fn projection(&self) -> kouphonic::library_fields::projection::ProjectionStamp {
        self.basis.projection
    }
    pub(super) fn registry(&self) -> &Arc<kouphonic::library_fields::FieldRegistry> {
        &self.registry
    }
    pub(super) fn registry_document(&self) -> &Arc<[u8]> {
        &self.document
    }
    pub(super) fn query(&self) -> &Query {
        &self.basis.query
    }
    pub(super) fn order(&self) -> MemberOrder {
        self.basis.order
    }
}
pub(super) struct WidthCommitProof {
    header: HeaderProof,
    request_id: u64,
    baseline: Arc<kouphonic::settings::MetadataSettings>,
    count: u64,
}
impl WidthCommitProof {
    pub(super) fn old_basis(&self) -> &CellBasis {
        &self.header.basis
    }
    pub(super) fn old_scope(&self) -> s::ScopeStamp {
        self.header.scope()
    }
    pub(super) fn old_projection(&self) -> kouphonic::library_fields::projection::ProjectionStamp {
        self.header.projection()
    }
    pub(super) fn old_registry(&self) -> &Arc<kouphonic::library_fields::FieldRegistry> {
        self.header.registry()
    }
    pub(super) fn request_id(&self) -> u64 {
        self.request_id
    }
}
pub(super) struct WidthAdoption {
    proof: WidthCommitProof,
    basis: CellBasis,
    registry: Arc<kouphonic::library_fields::FieldRegistry>,
    _document: Arc<[u8]>,
    _saved: Arc<kouphonic::settings::MetadataSettings>,
}
impl WidthAdoption {
    pub(super) fn new_scope(&self) -> s::ScopeStamp {
        self.scope()
    }
    pub(super) fn new_projection(&self) -> kouphonic::library_fields::projection::ProjectionStamp {
        self.projection()
    }
    pub(super) fn old_basis(&self) -> &CellBasis {
        self.proof.old_basis()
    }
    pub(super) fn new_basis(&self) -> &CellBasis {
        &self.basis
    }
    pub(super) fn old_scope(&self) -> s::ScopeStamp {
        self.proof.old_scope()
    }
    pub(super) fn scope(&self) -> s::ScopeStamp {
        self.basis.scope
    }
    pub(super) fn old_projection(&self) -> kouphonic::library_fields::projection::ProjectionStamp {
        self.proof.old_projection()
    }
    pub(super) fn projection(&self) -> kouphonic::library_fields::projection::ProjectionStamp {
        self.basis.projection
    }
    pub(super) fn registry(&self) -> &Arc<kouphonic::library_fields::FieldRegistry> {
        &self.registry
    }
    pub(super) fn count(&self) -> u64 {
        self.proof.count
    }
    pub(super) fn request_id(&self) -> u64 {
        self.proof.request_id
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
struct HeaderState {
    checked: u64,
    total: Option<u64>,
    ready: bool,
    pending: bool,
}

const CONTINUATION_DEFER: std::time::Duration = std::time::Duration::from_millis(16);
#[cfg(test)]
type ContinuationTestPost = Box<dyn Fn(CollectionContinuationDelivery) -> bool + Send + Sync>;
#[cfg(test)]
thread_local! {
    static CONTINUATION_TEST_POST: RefCell<Option<ContinuationTestPost>> = const { RefCell::new(None) };
}
struct PresentationTurn<'a>(&'a Cell<bool>);
impl Drop for PresentationTurn<'_> {
    fn drop(&mut self) {
        self.0.set(false);
    }
}
#[cfg(test)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ContinuationWork {
    arms: usize,
    fires: usize,
    services: usize,
    rejected: usize,
}
macro_rules! continuation_work {
    ($owner:expr, $field:ident) => {
        #[cfg(test)]
        {
            let mut work = $owner.continuation_work.get();
            work.$field += 1;
            $owner.continuation_work.set(work);
        }
    };
}

// Test-only operation counts, independent of fixture crate registration. The
// production path has no counter storage, branches or payload owners.
#[cfg(test)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct CatalogProjectionWork {
    page_vectors: usize,
    rows: usize,
    leases: usize,
    check_vectors: usize,
    check_values: usize,
    publications: usize,
}
#[cfg(test)]
thread_local! {
    static CATALOG_PROJECTION_WORK: Cell<CatalogProjectionWork> = const {
        Cell::new(CatalogProjectionWork {
            page_vectors: 0, rows: 0, leases: 0,
            check_vectors: 0, check_values: 0, publications: 0,
        })
    };
}
macro_rules! catalog_projection_work {
    ($work:ident => $body:block) => {
        #[cfg(test)]
        CATALOG_PROJECTION_WORK.with(|counter| {
            let mut $work = counter.get();
            $body
            counter.set($work);
        });
    };
}

/// Fixed owner slots memoize level observations. Original matching failures and
/// explicit user actions are edges and mint a new occurrence even with equal text.
#[derive(Clone, Copy)]
enum ErrorOwner {
    Queue,
    Dense,
    Catalog,
    Destinations,
    Selection,
    Deletion,
    Action,
    Artwork,
    Receipt,
}
const ERROR_OWNERS: usize = 9;
#[derive(Clone)]
struct ErrorOccurrence {
    serial: u64,
    message: String,
}

pub struct Coordinator {
    fields: field_integration::Fields,
    app: Rc<Application>,
    view: slint::Weak<MainWindow>,
    songs: Rc<ContinuousModel>,
    detail_model: Rc<ContinuousModel>,
    pub table: Rc<TableBinding>,
    queue: Rc<queue_binding::Binding>,
    queue_display: Rc<QueueDisplay>,
    art: Rc<RefCell<Session>>,
    dense: RefCell<DenseDisplay>,
    catalog: RefCell<CatalogPager>,
    destinations: RefCell<CatalogPager>,
    selection: RefCell<Selection>,
    groups: RefCell<group_checks::Selection>,
    interaction: RefCell<interaction_actions::State>,
    interaction_ui: interaction_binding::Presentation,
    queue_member_input: RefCell<queue_member_binding::Input>,
    queue_follow: queue_follow_binding::Follow,
    deletion: RefCell<Deletion>,
    pending: RefCell<Vec<Pending>>,
    catalog_completion: RefCell<Option<CollectionCompletion>>,
    control: RefCell<Option<ControlPending>>,
    serials: Cell<[u64; 7]>,
    control_serial: Cell<u64>,
    epoch: Cell<u64>,
    scope_spec: RefCell<Option<ScopeSpec>>,
    scope_source: RefCell<Option<s::Source>>,
    section: Cell<i32>,
    detail: RefCell<Option<CollectionRow>>,
    detail_epoch: Cell<u64>,
    detail_order: Cell<MemberOrder>,
    detail_sort: Cell<i32>,
    detail_desc: Cell<bool>,
    seen_dense: Cell<u64>,
    seen_catalog: Cell<u64>,
    seen_catalog_counts: Cell<u64>,
    seen_destination: Cell<u64>,
    seen_checks: RefCell<Vec<(PlaylistId, Option<bool>)>>,
    summary_dirty: Cell<bool>,
    checked: Cell<u64>,
    table_total: Cell<Option<u64>>,
    playlist_total: Cell<Option<u64>>,
    table_header: Cell<Option<HeaderState>>,
    playlist_header: Cell<Option<HeaderState>>,
    visible_key: RefCell<Vec<(usize, TrackId)>>,
    artwork_edge: Cell<u32>,
    action: RefCell<Option<Driver>>,
    action_dialog: Cell<Option<i32>>,
    action_queue_create: Cell<bool>,
    action_transferred: Cell<bool>,
    fatal_sql: Cell<bool>,
    source: RefCell<Option<Source>>,
    staging: RefCell<Option<Staging>>,
    dialog: RefCell<Option<Dialog>>,
    delete_dialog_serial: Cell<Option<i32>>,
    delete_opened: Cell<bool>,
    delete_reported: Cell<bool>,
    delete_detail: RefCell<Option<DetailDeleteCaption>>,
    detail_delete: RefCell<Option<DetailDeleteIntent>>,
    playlist_revision: RefCell<String>,
    destination_revision: RefCell<String>,
    dialog_revision: RefCell<String>,
    dialog_epoch: Cell<u64>,
    library_revision: Cell<u64>,
    recovery_serial: Cell<u64>,
    owner_progress: Cell<u64>,
    keyboard_navigation: Cell<u64>,
    keyboard: RefCell<KeyboardContinuation<KeyboardAdmission>>,
    keyboard_retirement: RefCell<Option<KeyboardRetirement>>,
    #[cfg(test)]
    keyboard_row_ticket: Cell<Option<RowTicket>>,
    #[cfg(test)]
    keyboard_preparation_ticket: Cell<Option<QueueTicket>>,
    catalog_revision: Cell<Option<u64>>,
    count_dirty: Cell<bool>,
    detail_refresh: Cell<bool>,
    refresh_catalog: Cell<bool>,
    counts_invalid: Cell<bool>,
    retaining_catalog: Cell<bool>,
    member_count_scan: Cell<Option<w::ScanToken>>,
    member_count_failed: RefCell<Vec<CollectionStamp>>,
    closing: Cell<bool>,
    continuation: RefCell<Option<CollectionContinuationSubscription>>,
    continuation_timer: slint::Timer,
    continuation_scheduled: Cell<bool>,
    continuation_servicing: Cell<bool>,
    presenting: Cell<bool>,
    close_progress: RefCell<Option<Box<dyn Fn()>>>,
    #[cfg(test)]
    continuation_work: Cell<ContinuationWork>,
    art_started: Cell<bool>,
    art_closed: Cell<bool>,
    last_lost: Cell<u64>,
    #[cfg(test)]
    reclaim_probe: Cell<Option<ReclaimProbe>>,
    last_queue: RefCell<Vec<CollectionStamp>>,
    last_catalog_revision: Cell<Option<u64>>,
    last_selection_revision: Cell<u64>,
    error_serial: Cell<u64>,
    owner_errors: RefCell<[Option<ErrorOccurrence>; ERROR_OWNERS]>,
    last_error: RefCell<Option<ErrorOccurrence>>,
    queue_error_feedback: RefCell<
        Option<(
            kouphonic::application::QueueAcknowledgment,
            slint::SharedString,
        )>,
    >,
}
impl Coordinator {
    pub fn attach(view: &MainWindow, app: Rc<Application>, songs: Rc<ContinuousModel>) -> Rc<Self> {
        let owner: Rc<Self> = Rc::new_cyclic(|weak: &std::rc::Weak<Self>| {
            let target = weak.clone();
            let table = table_binding::register(
                view,
                Rc::new(move |intent, x, y| {
                    if let Some(owner) = target.upgrade() {
                        owner.row_intent(intent, x, y);
                    }
                }),
            );
            let target = weak.clone();
            let queue = queue_binding::register(
                view,
                app.clone(),
                Rc::new(move |destination| {
                    if let Some(owner) = target.upgrade() {
                        owner.queue_destination(destination);
                    }
                }),
            );
            Self {
                fields: field_integration::Fields::new(app.collection_page_budget()),
                app: app.clone(),
                view: view.as_weak(),
                songs,
                detail_model: Rc::new(ContinuousModel::new()),
                table,
                queue,
                queue_display: Rc::new(QueueDisplay::new(app.collection_page_budget())),
                art: Rc::new(RefCell::new(Session::default())),
                dense: RefCell::new(DenseDisplay::new(app.collection_page_budget())),
                catalog: RefCell::new(CatalogPager::default()),
                destinations: RefCell::new({
                    let mut pager = CatalogPager::default();
                    pager.clear();
                    pager
                }),
                selection: RefCell::new(Selection::new()),
                groups: RefCell::new(group_checks::Selection::default()),
                interaction: RefCell::new(interaction_actions::State::default()),
                interaction_ui: interaction_binding::Presentation::default(),
                queue_member_input: RefCell::new(queue_member_binding::Input::default()),
                queue_follow: queue_follow_binding::Follow::default(),
                deletion: RefCell::new(Deletion::new()),
                pending: RefCell::new(Vec::with_capacity(7)),
                catalog_completion: RefCell::new(None),
                control: RefCell::new(None),
                serials: Cell::new([0; 7]),
                control_serial: Cell::new(1u64 << 63),
                epoch: Cell::new(0),
                scope_spec: RefCell::new(None),
                scope_source: RefCell::new(None),
                section: Cell::new(-1),
                detail: RefCell::new(None),
                detail_epoch: Cell::new(0),
                detail_order: Cell::new(MemberOrder::Stored),
                detail_sort: Cell::new(-1),
                detail_desc: Cell::new(false),
                seen_dense: Cell::new(u64::MAX),
                seen_catalog: Cell::new(u64::MAX),
                seen_catalog_counts: Cell::new(u64::MAX),
                seen_destination: Cell::new(u64::MAX),
                seen_checks: RefCell::new(Vec::new()),
                summary_dirty: Cell::new(false),
                checked: Cell::new(0),
                table_total: Cell::new(None),
                playlist_total: Cell::new(None),
                table_header: Cell::new(None),
                playlist_header: Cell::new(None),
                visible_key: RefCell::new(Vec::new()),
                artwork_edge: Cell::new(0),
                action: RefCell::new(None),
                action_dialog: Cell::new(None),
                action_queue_create: Cell::new(false),
                action_transferred: Cell::new(false),
                fatal_sql: Cell::new(false),
                source: RefCell::new(None),
                staging: RefCell::new(None),
                dialog: RefCell::new(None),
                delete_dialog_serial: Cell::new(None),
                delete_opened: Cell::new(false),
                delete_reported: Cell::new(false),
                delete_detail: RefCell::new(None),
                detail_delete: RefCell::new(None),
                playlist_revision: RefCell::new(String::new()),
                destination_revision: RefCell::new(String::new()),
                dialog_revision: RefCell::new(String::new()),
                dialog_epoch: Cell::new(0),
                library_revision: Cell::new(0),
                recovery_serial: Cell::new(0),
                owner_progress: Cell::new(0),
                keyboard_navigation: Cell::new(1),
                keyboard: RefCell::new(KeyboardContinuation::default()),
                keyboard_retirement: RefCell::new(None),
                #[cfg(test)]
                keyboard_row_ticket: Cell::new(None),
                #[cfg(test)]
                keyboard_preparation_ticket: Cell::new(None),
                catalog_revision: Cell::new(None),
                count_dirty: Cell::new(true),
                detail_refresh: Cell::new(false),
                refresh_catalog: Cell::new(false),
                counts_invalid: Cell::new(false),
                retaining_catalog: Cell::new(false),
                member_count_scan: Cell::new(None),
                member_count_failed: RefCell::new(Vec::new()),
                closing: Cell::new(false),
                continuation: RefCell::new(None),
                continuation_timer: slint::Timer::default(),
                continuation_scheduled: Cell::new(false),
                continuation_servicing: Cell::new(false),
                presenting: Cell::new(false),
                close_progress: RefCell::new(None),
                #[cfg(test)]
                continuation_work: Cell::new(ContinuationWork::default()),
                art_started: Cell::new(false),
                art_closed: Cell::new(false),
                last_lost: Cell::new(0),
                #[cfg(test)]
                reclaim_probe: Cell::new(None),
                last_queue: RefCell::new(Vec::new()),
                last_catalog_revision: Cell::new(None),
                last_selection_revision: Cell::new(0),
                error_serial: Cell::new(0),
                owner_errors: RefCell::new(std::array::from_fn(|_| None)),
                last_error: RefCell::new(None),
                queue_error_feedback: RefCell::new(None),
            }
        });
        view.set_detail_model(ModelRc::from(Rc::new(ContinuousListModel(
            owner.detail_model.clone(),
        ))));
        view.set_detail_data(ModelRc::from(owner.detail_model.clone()));
        view.set_queue_tracks(ModelRc::from(owner.queue_display.clone()));
        owner
            .table
            .set_document(view, app.snapshot().and_then(|s| s.fields.action_proof()));
        Self::callbacks(&owner, view);
        Self::field_callbacks(&owner, view);
        Self::interaction_ui_callbacks(&owner, view);
        Self::queue_member_callbacks(&owner, view);
        Self::queue_follow_callbacks(&owner, view);
        let weak=Rc::downgrade(&owner);
        view.on_thumbnail_cache_clear(move || {
            if let Some(owner)=weak.upgrade() && let Some(view)=owner.view.upgrade()
                && view.get_ready() && !view.get_closing() && !view.get_license_open()
                && !view.get_table_modal_blocked() && view.get_section()==2 && view.get_settings_category()==0 {
                owner.art.borrow_mut().clear_cached_thumbnails(&view,&owner.table);
            }
        });
        let weak = Rc::downgrade(&owner);
        view.on_queue_follow_visibility_changed(move |exposed| {
            if let Some(owner) = weak.upgrade() { owner.queue_follow_visibility(exposed); }
        });
        let weak = Rc::downgrade(&owner);
        view.on_queue_viewport_changed(move || {
            if let Some(owner) = weak.upgrade() { owner.queue_viewport_changed(); }
        });
        #[cfg(feature = "row-input-diagnostics")]
        Self::row_diagnostic_install(&owner);
        {
            let weak_owner = Rc::downgrade(&owner);
            view.on_collection_continuation_ready(move || {
                if let Some(owner) = weak_owner.upgrade() {
                    owner.arm_continuation();
                }
            });
            let weak = view.as_weak();
            let post: Box<dyn Fn(CollectionContinuationDelivery) -> bool + Send + Sync> =
                Box::new(move |delivery| {
                    let weak = weak.clone();
                    slint::invoke_from_event_loop(move || {
                        if let Some(view) = weak.upgrade() {
                            if delivery.delivered() {
                                view.invoke_collection_continuation_ready();
                            }
                        } else {
                            delivery.discard();
                        }
                    })
                    .is_ok()
                });
            #[cfg(test)]
            let post = CONTINUATION_TEST_POST
                .with(|replacement| replacement.borrow_mut().take())
                .unwrap_or(post);
            *owner.continuation.borrow_mut() =
                owner.app.register_collection_continuation(post).ok();
        }
        owner
    }
    fn arm_continuation(self: &Rc<Self>) {
        if !self
            .continuation
            .borrow()
            .as_ref()
            .is_some_and(|wake| wake.service_ready())
            || self.continuation_scheduled.replace(true)
        {
            return;
        }
        continuation_work!(self, arms);
        #[cfg(feature = "row-input-diagnostics")]
        nt::record(nt::Kind::WakeArm,0,[0;4]);
        let weak = Rc::downgrade(self);
        self.continuation_timer.start(
            slint::TimerMode::SingleShot,
            CONTINUATION_DEFER,
            move || {
                if let Some(owner) = weak.upgrade() {
                    owner.service_continuation();
                }
            },
        );
    }
    fn continuation_admitted(&self, view: &MainWindow, snapshot: &ApplicationSnapshot) -> bool {
        if self.presenting.get() {
            return false;
        }
        // Closing advances only the existing retirement branch of present().
        // It deliberately does not depend on normal Ready/sort/section state.
        if self.closing.get() {
            return true;
        }
        if view.get_closing()
            || !view.get_ready()
            || snapshot.state != ApplicationState::Ready
            || self.section.get() != view.get_section()
            || self.library_revision.get() != snapshot.database_generation
        {
            return false;
        }
        match view.get_section() {
            // The normal lifecycle owns sort/model reconciliation. A fast turn
            // may only use its already reconciled Songs model, never update it.
            0 => {
                !view.get_sort_pending()
                    && if self.fields.enabled.get() {
                        snapshot.fields.ready()
                            && self.scope_spec.borrow().is_none_or(|spec| {
                                spec.0 == snapshot.query_generation
                            })
                    } else {
                        self.songs.stamp.get() == PageStamp {
                            query_generation: snapshot.query_generation,
                            db_generation: snapshot.database_generation,
                        }
                    }
            }
            1 => true, // catalog/scope startup may progress before header Ready
            // Support demand continues on value overview and standalone Details.
            // ensure_scope/publish_fields still refuse hidden main tables.
            3 => view.get_metadata_card_visible(),
            5 => snapshot.fields.ready(), // Overview checks do not depend on a support card.
            4 => view.get_metadata_card_visible(), // Support owner progresses independently of detail readiness.
            _ => false,
        }
    }
    fn service_continuation(&self) {
        #[cfg(feature = "row-input-diagnostics")]
        nt::record(nt::Kind::WakeFire,0,[0;4]);
        self.continuation_scheduled.set(false);
        let live = self
            .continuation
            .borrow()
            .as_ref()
            .is_some_and(|wake| wake.begin_service());
        continuation_work!(self, fires);
        if !live || self.continuation_servicing.replace(true) {
            continuation_work!(self, rejected);
            return;
        }
        let _turn = PresentationTurn(&self.continuation_servicing);
        let Some(view) = self.view.upgrade() else {
            return;
        };
        let Some(snapshot) = self.app.snapshot() else {
            return;
        };
        if !self.continuation_admitted(&view, &snapshot) {
            #[cfg(feature = "row-input-diagnostics")]
            nt::record(nt::Kind::WakeReject,0,[0;4]);
            continuation_work!(self, rejected);
            return;
        }
        continuation_work!(self, services);
        #[cfg(feature = "row-input-diagnostics")]
        nt::record(nt::Kind::WakeService,0,[0;4]);
        self.present(&view, &snapshot);
        drop(_turn);
        if self.closing.get()
            && let Some(progress) = self.close_progress.borrow().as_ref()
        {
            progress();
        }
    }
    pub fn on_close_progress(&self, progress: impl Fn() + 'static) {
        *self.close_progress.borrow_mut() = Some(Box::new(progress));
    }
    pub fn stop_continuation(&self) {
        self.continuation_timer.stop();
        self.continuation_scheduled.set(false);
        if let Some(wake) = self.continuation.borrow().as_ref() {
            wake.disable();
        }
    }
    /// Called before ordinary Songs viewport admission as well as collection
    /// hydration; hidden original leases must not pin the four shared slots.
    pub fn prepare_song_hydration(&self) {
        self.queue_display.evict_suspended_projection();
        self.catalog.borrow_mut().evict_suspended_projection();
    }
    fn error(&self, message: impl Into<String>) {
        let serial = self
            .error_serial
            .get()
            .checked_add(1)
            .expect("Error occurrence exhausted");
        debug_assert!(
            self.last_error
                .borrow()
                .as_ref()
                .is_none_or(|old| old.serial < serial)
        );
        self.error_serial.set(serial);
        let occurrence = ErrorOccurrence {
            serial,
            // Match the existing owner error-projection bound, preserving UTF-8.
            message: message.into().chars().take(2048).collect(),
        };
        if let Some(view) = self.view.upgrade() {
            view.set_playlist_notice(occurrence.message.clone().into());
            super::notification_root::occurrence(
                &view,
                super::notifications::Owner::Collection,
                occurrence.serial,
                0,
                &occurrence.message,
            );
        }
        *self.last_error.borrow_mut() = Some(occurrence);
    }
    fn owner_failed(&self, owner: ErrorOwner, message: impl Into<String>) {
        self.error(message);
        self.owner_errors.borrow_mut()[owner as usize] = self.last_error.borrow().clone();
    }
    fn observe_error(&self, owner: ErrorOwner, message: Option<String>) {
        let message = message.map(|text| text.chars().take(2048).collect::<String>());
        let same = self.owner_errors.borrow()[owner as usize]
            .as_ref()
            .map(|e| e.message.as_str())
            == message.as_deref();
        if same {
            return;
        }
        if let Some(message) = message {
            self.owner_failed(owner, message);
        } else {
            self.owner_errors.borrow_mut()[owner as usize] = None;
        }
    }
    fn route_failed(&self, route: Route, message: impl Into<String>) {
        let owner = match route {
            Route::QueueDisplay(_) => Some(ErrorOwner::Queue),
            Route::Dense(_) => Some(ErrorOwner::Dense),
            Route::Catalog(_, false) => Some(ErrorOwner::Catalog),
            Route::Catalog(_, true) => Some(ErrorOwner::Destinations),
            Route::Selection(_) => Some(ErrorOwner::Selection),
            Route::Deletion(_) => Some(ErrorOwner::Deletion),
            Route::Action(_) => Some(ErrorOwner::Action),
            _ => None,
        };
        if let Some(owner) = owner {
            self.owner_failed(owner, message);
        } else {
            self.error(message);
        }
    }
    fn bump(&self) -> u64 {
        let next = self
            .epoch
            .get()
            .checked_add(1)
            .expect("collection display identity exhausted");
        self.epoch.set(next);
        next
    }
    fn free(&self, client: Client) -> bool {
        !self.pending.borrow().iter().any(|p| p.client == client)
    }
    fn enqueue(&self, client: Client, route: Route, request: w::Request) -> bool {
        self.enqueue_proved(client, route, request, None)
    }
    fn enqueue_proved(
        &self,
        client: Client,
        route: Route,
        request: w::Request,
        field_proof: Option<FieldActionProof>,
    ) -> bool {
        if !self.free(client) {
            return false;
        }
        if client == Client::Display
            && let w::Request::Selection(s::Request::InspectPoint { track, .. }) = &request
        {
            self.table.point_requested(*track);
        }
        let mut serials = self.serials.get();
        let index = client as usize;
        serials[index] = serials[index]
            .checked_add(1)
            .expect("collection client identity exhausted");
        self.serials.set(serials);
        #[cfg(feature = "row-input-diagnostics")]
        nt::record(nt::Kind::Enqueue,0,[client as u64,serials[index],nt::request_kind(&request),0]);
        #[cfg(feature = "row-input-diagnostics")]
        self.row_diagnostic_enqueue(client, serials[index], route, &request);
        self.pending.borrow_mut().push(Pending {
            client,
            local: serials[index],
            route,
            request: Some(request),
            field_proof,
            dialog_opening: matches!(route, Route::Mutation(serial) if serial >= 0)
                .then(|| self.dialog_epoch.get()),
        });
        true
    }
    fn dispatch(&self) {
        if let Some(view) = self.view.upgrade() {
            self.project_group_check_state(&view);
        }
        let candidate = {
            let mut pending = self.pending.borrow_mut();
            pending.iter_mut().find_map(|p| {
                p.request
                    .take()
                    .map(|request| (p.client, p.local, p.route, request, p.field_proof))
            })
        };
        if let Some((client, local, route, request, proof)) = candidate {
            let observation = match route {
                Route::Action(driver_local) => self
                    .action
                    .borrow()
                    .as_ref()
                    .map(|driver| (driver.ticket(), driver_local)),
                _ => None,
            };
            if let Some((ticket, driver_local)) = observation {
                self.interaction_driver_request_started(ticket, driver_local, &request);
            }
            let result = if let Some(proof) = proof {
                self.app
                    .try_field_collection_request(client, local, request, proof)
            } else {
                self.app.try_collection_request(client, local, request)
            };
            if let Some((ticket, driver_local)) = observation {
                if result.is_ok() {
                    self.interaction_driver_request_accepted(ticket, driver_local);
                } else {
                    // The facade returned this exact request without execution.
                    self.interaction_driver_not_admitted(ticket, driver_local);
                }
            }
            #[cfg(feature = "row-input-diagnostics")]
            self.row_diagnostic_admission(client, local, &result);
            if let Err((admission, request)) = result {
                if matches!(
                    admission,
                    kouphonic::application::CommandAdmission::Busy
                        | kouphonic::application::CommandAdmission::Full
                ) {
                    if let Some(p) = self
                        .pending
                        .borrow_mut()
                        .iter_mut()
                        .find(|p| p.client == client && p.local == local)
                    {
                        p.request = Some(*request);
                    }
                } else {
                    let rejected = {
                        let mut pending = self.pending.borrow_mut();
                        pending
                            .iter()
                            .position(|p| p.client == client && p.local == local)
                            .map(|i| pending.remove(i))
                    };
                    let obsolete_open =
                        matches!(route, Route::Groups(id) if self.groups.borrow().pending_open(id));
                    if matches!(&*request, w::Request::Selection(s::Request::OpenScope { .. }))
                        && matches!(route, Route::Table(original, _) if self.table.actions.borrow().reply_current(original) == Ok(true))
                    {
                        self.fail_track_content(&format!("Songs could not be displayed: {admission:?}"));
                    }
                    if let Some(rejected) = rejected {
                        self.not_admitted(rejected.route);
                    }
                    if matches!(*request, w::Request::Selection(s::Request::OpenCapture { .. })) {
                        match route {
                            Route::Action(_) => {
                                if let Some(driver) = self.action.borrow_mut().as_mut()
                                    && driver.is_keyboard_row_play()
                                {
                                    driver.cancel();
                                }
                            }
                            Route::Table(..) => self.supersede_row_play_capture(),
                            _ => (),
                        }
                    }
                    let obsolete_catalog = match route {
                        Route::FieldCatalog(stamp) => self
                            .view
                            .upgrade()
                            .is_none_or(|view| !self.group_catalog_current(&view, stamp)),
                        _ => false,
                    };
                    if !self.closing.get() && !obsolete_catalog && !obsolete_open {
                        self.error(format!(
                            "Collection request was not admitted: {admission:?}"
                        ));
                    }
                }
            }
        }
        let request = {
            let mut control = self.control.borrow_mut();
            control
                .as_mut()
                .and_then(|c| c.control.take().map(|request| (c.local, request)))
        };
        if let Some((local, request)) = request {
            match self.app.try_collection_control(local, request) {
                Ok(()) => self.observe_error(ErrorOwner::Receipt, None),
                Err(error) => {
                    if let Some(control) = self.control.borrow_mut().as_mut() {
                        control.control = Some(request);
                    }
                    if !matches!(
                        error,
                        kouphonic::application::CommandAdmission::Busy
                            | kouphonic::application::CommandAdmission::Full
                    ) {
                        self.observe_error(
                            ErrorOwner::Receipt,
                            Some(format!(
                                "Collection receipt request was not admitted: {error:?}"
                            )),
                        );
                    }
                }
            }
        }
    }
    fn callbacks(owner: &Rc<Self>, view: &MainWindow) {
        let weak = Rc::downgrade(owner);
        view.on_table_keyboard_cancelled(move || {
            if let Some(owner) = weak.upgrade() {
                owner.retire_keyboard();
            }
        });
        let weak = Rc::downgrade(owner);
        view.on_table_keyboard_suspended(move || {
            if let Some(owner) = weak.upgrade() {
                owner.suspend_keyboard();
                owner.discard_row_play();
            }
        });
        let weak = Rc::downgrade(owner);
        view.on_table_keyboard_request(move |index, action, scope, publication| {
            if let Some(owner) = weak.upgrade() {
                owner.keyboard_request(index, action, &scope, &publication);
            }
            // Refusal is handled too: never fall through to fresh row authority.
            true
        });
        let weak = Rc::downgrade(owner);
        view.on_collection_recovery_retry(move || {
            if let Some(owner) = weak.upgrade() {
                let serial = owner
                    .recovery_serial
                    .get()
                    .checked_add(1)
                    .expect("terminal recovery identity exhausted");
                owner.recovery_serial.set(serial);
                if owner.fatal_sql.get() {
                    // This independent original-worker cleanup can still join;
                    // the unavailable SQL token owners remain sealed.
                    if owner.art.borrow().can_retry_cleanup() {
                        owner
                            .art
                            .borrow_mut()
                            .terminal_wakeup(TerminalWake::Retry(serial));
                    }
                } else {
                    owner.terminal_wakeup(TerminalWake::Retry(serial));
                    if !owner.closing.get()
                        && let Some(view) = owner.view.upgrade()
                    {
                        owner.queue.retry_preferences(&view, &owner.app);
                    }
                }
            }
        });
        let weak = Rc::downgrade(owner);
        view.on_detail_sort(move |column| {
            if let Some(owner) = weak.upgrade()
                && let Some(view) = owner.view.upgrade()
                && (0..4).contains(&column)
                && !owner.closing.get()
            {
                TableBinding::retire_before(&view);
                let descending = owner.detail_sort.get() == column && !owner.detail_desc.get();
                owner.detail_sort.set(column);
                owner.detail_desc.set(descending);
                owner.detail_order.set(MemberOrder::Sorted);
                view.set_detail_sort_column(column);
                view.set_detail_sort_descending(descending);
                view.invoke_reset_detail_presentation();
                owner.scope_spec.borrow_mut().take();
            }
        });
        let weak = Rc::downgrade(owner);
        view.on_collection_navigation(move |section| {
            #[cfg(feature = "row-input-diagnostics")]
            { nt::marker(None);nt::record(nt::Kind::Input,0,[section as u64,0,0,0]); }
            if let Some(owner) = weak.upgrade() {
                if let Some(view) = owner.view.upgrade() {
                    if owner.detail_delete.borrow_mut().take().is_some() {
                        owner.selection.borrow_mut().navigate();
                    }
                    if owner.delete_detail.borrow().is_some() && owner.deletion.borrow().busy() {
                        // An acquired request/reply remains with Deletion; only
                        // its intent is cancelled when the detail visit leaves.
                        owner.deletion.borrow_mut().cancel();
                    }
                    owner.retire_group_visit(&view);
                    if owner.section.get() == 1 && section != 1 {
                        // A playlist detail is part of the same catalog visit.
                        // Retain SQL checks and retire the old page's UI authority.
                        if section != 4 || owner.detail.borrow().is_none() {
                            owner.selection.borrow_mut().navigate();
                        }
                        owner.playlist_revision.borrow_mut().clear();
                        view.set_playlist_revision("".into());
                        view.set_playlist_selection_ready(false);
                        view.set_playlist_capture("".into());
                    } else if !matches!(section, 1 | 4)
                        && owner.selection.borrow().scope().is_some()
                    {
                        owner.selection.borrow_mut().navigate();
                    }
                    owner.discard_width_renewal(&view);
                    owner.search_navigation(&view);
                    owner.revoke_header(&view);
                }
                owner.section.set(-1);
            }
        });
        let weak = Rc::downgrade(owner);
        view.on_playlist_opened(move |token, revision| {
            if let Some(owner) = weak.upgrade() {
                owner.open_detail(&token, &revision);
            }
        });
        let weak = Rc::downgrade(owner);
        view.on_playlist_back(move || {
            if let Some(owner) = weak.upgrade()
                && let Some(view) = owner.view.upgrade()
            {
                view.invoke_navigate(1);
                owner.catalog.borrow_mut().resume_current();
            }
        });
        let weak = Rc::downgrade(owner);
        view.on_playlist_checked(move |token, desired, revision| {
            if let Some(owner) = weak.upgrade()
                && let Some(row) = owner.lookup(&token, &revision, false)
                && let CollectionId::Playlist(id) = row.stamp.id
            {
                let result = owner.selection.borrow_mut().click(id, desired);
                if let Err(error) = result {
                    owner.error(error);
                } else if let Some(view) = owner.view.upgrade() {
                    owner.publish_catalog(&view, false);
                    if let Some(snapshot) = owner.app.snapshot() {
                        owner.publish_selection_state(&view, &snapshot);
                    }
                }
            }
        });
        let weak = Rc::downgrade(owner);
        view.on_playlist_all(move |desired, revision| {
            if let Some(owner) = weak.upgrade()
                && owner.revision_matches(&revision)
            {
                let result = owner.selection.borrow_mut().select_all(desired);
                if let Err(error) = result {
                    owner.error(error);
                } else if let Some(view) = owner.view.upgrade() {
                    owner.publish_catalog(&view, false);
                    if let Some(snapshot) = owner.app.snapshot() {
                        owner.publish_selection_state(&view, &snapshot);
                    }
                }
            }
        });
        let weak = Rc::downgrade(owner);
        view.on_playlist_page(move |cursor, revision, destination| {
            if let Some(owner) = weak.upgrade()
                && owner.revision_matches(&revision)
            {
                owner.page(&cursor, destination);
            }
        });
        let weak = Rc::downgrade(owner);
        view.on_destination_page(move |cursor, revision, source| {
            if let Some(owner) = weak.upgrade()
                && owner.dialog_revision.borrow().as_str() == revision.as_str()
                && owner.track_source_matches(&source)
            {
                owner.page(&cursor, true);
            }
        });
        let weak = Rc::downgrade(owner);
        view.on_playlist_create(move || {
            if let Some(owner) = weak.upgrade() {
                owner.open_dialog(Dialog::Create);
            }
        });
        let weak = Rc::downgrade(owner);
        view.on_playlist_edit(move |token, scope| {
            if let Some(owner) = weak.upgrade()
                && let Some(view) = owner.view.upgrade()
                && view.get_main_content_visible()
                && view.get_table_scope() == scope
                && let Some(row) = owner
                    .detail
                    .borrow()
                    .as_ref()
                    .filter(|r| key(r.stamp) == token.as_str())
                    .cloned()
            {
                owner.open_dialog(Dialog::Rename(row.stamp));
            }
        });
        let weak = Rc::downgrade(owner);
        view.on_playlist_delete(move |token, scope| {
            if let Some(owner) = weak.upgrade()
                && let Some(view) = owner.view.upgrade()
                && view.get_main_content_visible()
                && view.get_table_scope() == scope
                && let Some(row) = owner
                    .detail
                    .borrow()
                    .as_ref()
                    .filter(|r| key(r.stamp) == token.as_str())
                    .cloned()
            {
                owner.prepare_delete(Some(row));
            }
        });
        let weak = Rc::downgrade(owner);
        view.on_playlist_action(move |action, token, revision, bulk| {
            if let Some(owner) = weak.upgrade() {
                owner.playlist_action(action, &token, &revision, bulk);
            }
        });
        let weak = Rc::downgrade(owner);
        view.on_table_menu_chosen(move |capture, action| {
            if let Some(owner) = weak.upgrade() {
                owner.table_action(&capture, action);
            }
        });
        let weak = Rc::downgrade(owner);
        view.on_playlist_draft_edited(move |raw| {
            if let Some(owner) = weak.upgrade()
                && let Some(view) = owner.view.upgrade()
            {
                let normalized =
                    super::playlist_presentation::normalized_name(raw.as_str()).unwrap_or("");
                view.set_playlist_validated_draft(raw.clone());
                view.set_playlist_normalized_name(normalized.into());
            }
        });
        let weak = Rc::downgrade(owner);
        view.on_playlist_submitted(move |action, serial, target, name, revision, source| {
            if let Some(owner) = weak.upgrade() {
                owner.submit_dialog(action, serial, &target, &name, &revision, &source);
            }
        });
        let weak = Rc::downgrade(owner);
        view.on_playlist_dialog_dismissed(move |source| {
            if let Some(owner) = weak.upgrade() {
                owner.dismiss_dialog(&source);
            }
        });
        let weak = Rc::downgrade(owner);
        view.on_queue_dismissed(move || {
            if let Some(owner) = weak.upgrade() {
                owner.dismiss_source();
            }
        });
    }
    fn revision_matches(&self, revision: &str) -> bool {
        !self.closing.get()
            && !revision.is_empty()
            && self.view.upgrade().is_some_and(|view| {
                view.get_section() == 1 && view.get_main_content_visible()
            })
            && self.playlist_revision.borrow().as_str() == revision
    }
    fn lookup(&self, token: &str, revision: &str, destination: bool) -> Option<CollectionRow> {
        if self.closing.get()
            || (!destination
                && self
                    .view
                    .upgrade()
                    .is_none_or(|view| !view.get_main_content_visible()))
            || if destination {
                self.dialog_revision.borrow().as_str() != revision
            } else {
                !self.revision_matches(revision)
            }
        {
            return None;
        }
        let pager = if destination {
            self.destinations.borrow()
        } else {
            self.catalog.borrow()
        };
        pager
            .page()?
            .rows
            .iter()
            .find(|r| {
                if destination {
                    format!("{}@{}", key(r.stamp), self.destination_revision.borrow()) == token
                } else {
                    key(r.stamp) == token
                }
            })
            .cloned()
    }
    fn page(&self, cursor: &str, destination: bool) {
        let cursor = if destination {
            let revision = self.destination_revision.borrow();
            let Some((direction, supplied)) = cursor.split_once('@') else {
                return;
            };
            if supplied != revision.as_str() {
                return;
            }
            direction
        } else {
            cursor
        };
        let mut pager = if destination {
            self.destinations.borrow_mut()
        } else {
            self.catalog.borrow_mut()
        };
        if cursor == "previous" {
            pager.previous_page();
        } else if cursor == "next" {
            pager.next_page();
        }
    }
    fn open_detail(&self, token: &str, revision: &str) {
        let document = self.field_document();
        if self.fields.enabled.get() && document.is_none() {
            self.error("The field document is synchronizing.");
            return;
        }
        let Some(row) = self.lookup(token, revision, false) else {
            return;
        };
        let Some(view) = self.view.upgrade() else {
            return;
        };
        self.field_scope_intent(document);
        view.invoke_interaction_navigation();
        view.invoke_retire_collection_overlays();
        *self.detail.borrow_mut() = Some(detail_copy(&row));
        self.detail_epoch.set(self.bump());
        self.detail_order.set(MemberOrder::Stored);
        self.detail_sort.set(-1);
        self.detail_desc.set(false);
        *self.fields.query.borrow_mut() = Query::for_field(
            "",
            kouphonic::library_fields::FieldId::TITLE,
            Direction::Ascending,
        )
        .expect("The default Playlist query is valid");
        self.fields.search_text.borrow_mut().clear();
        view.set_group_tracks(false);
        TableBinding::retire_before(&view);
        view.set_detail_sort_column(-1);
        view.set_detail_sort_descending(false);
        view.invoke_reset_detail_presentation();
        self.scope_spec.borrow_mut().take();
        self.detail_refresh.set(false);
        view.set_detail_token(key(row.stamp).into());
        view.set_detail_name(row.name.as_ref().into());
        view.set_detail_available(true);
        self.catalog.borrow_mut().suspend_projection();
        view.set_playlist_rows(ModelRc::default());
        self.destinations.borrow_mut().clear();
        view.set_playlist_destinations(ModelRc::default());
        view.invoke_navigate(4);
        self.section.set(-1);
    }
    fn open_dialog(&self, dialog: Dialog) {
        if self.interaction_busy() {
            self.error("Another captured action is pending.");
            return;
        }
        let Some(view) = self.view.upgrade() else {
            return;
        };
        if self.closing.get() {
            return;
        }
        let (kind, target, label, source) = match &dialog {
            Dialog::Create => (
                PlaylistDialogKind::Create,
                String::new(),
                String::new(),
                String::new(),
            ),
            Dialog::Rename(stamp) => {
                let label = self
                    .detail
                    .borrow()
                    .as_ref()
                    .filter(|r| r.stamp == *stamp)
                    .map(|r| r.name.to_string());
                let Some(label) = label else {
                    self.error("The open playlist changed before Rename.");
                    return;
                };
                (
                    PlaylistDialogKind::Rename,
                    key(*stamp),
                    label,
                    String::new(),
                )
            }
            Dialog::Destination(serial) => (
                PlaylistDialogKind::Destination,
                String::new(),
                String::new(),
                format!("track-menu:{serial}"),
            ),
            Dialog::CapturedDestination(serial) => (
                PlaylistDialogKind::Destination,
                String::new(),
                String::new(),
                format!("captured:{serial}"),
            ),
            Dialog::Delete(handle) => (
                PlaylistDialogKind::Delete,
                handle.clone(),
                self.delete_detail.borrow().as_ref().map_or_else(
                    || format!("{} selected playlist(s)", self.deletion.borrow().captured_count().unwrap_or(0)),
                    |captured| captured.name.to_string(),
                ),
                handle.clone(),
            ),
        };
        TableBinding::retire_before(&view);
        let opening = self.bump();
        self.dialog_epoch.set(opening);
        let revision = format!("dialog:{opening}");
        *self.dialog_revision.borrow_mut() = revision.clone();
        view.set_playlist_dialog_revision(revision.into());
        *self.dialog.borrow_mut() = Some(dialog);
        view.invoke_open_playlist_dialog(kind, target.into(), label.into(), source.into());
    }
    fn track_source_matches(&self, source: &str) -> bool {
        matches!(self.dialog.borrow().as_ref(),Some(Dialog::Destination(serial)) if source==format!("track-menu:{serial}"))
            || matches!(self.dialog.borrow().as_ref(),Some(Dialog::CapturedDestination(serial)) if source==format!("captured:{serial}"))
    }
    fn table_action(&self, capture: &str, action: i32) {
        if self.interaction_busy() {
            self.error("Another captured action is pending.");
            return;
        }
        let Some(serial) = capture
            .strip_prefix("m:")
            .and_then(|v| v.parse::<u64>().ok())
        else {
            return;
        };
        let mapped = match action {
            0 => Action::AddPlaylist,
            1 => Action::AddQueue,
            2 | 4 => Action::Play,
            3 => Action::RemoveFromPlaylist,
            _ => return,
        };
        let token = match self.table.actions.borrow().target(serial, mapped) {
            Ok(token) => token,
            Err(error) => {
                self.error(format!("Song action is no longer available: {error:?}"));
                return;
            }
        };
        let Some(view) = self.view.upgrade() else {
            return;
        };
        match action {
            0 => {
                *self.source.borrow_mut() = Some(Source::Track {
                    capture: token,
                    serial,
                });
                self.destinations.borrow_mut().reset(None);
                self.open_dialog(Dialog::Destination(serial));
            }
            1 => {
                *self.source.borrow_mut() = Some(Source::Track {
                    capture: token,
                    serial,
                });
                view.set_queue_source_capture(format!("track-menu:{serial}").into());
                view.set_queue_anchor_x(24.0);
                view.set_queue_anchor_y(80.0);
                view.invoke_open_queue_popup(true);
            }
            2 | 4 => {
                self.start_action(
                    Input::OrderedMenuTrack {
                        capture: token,
                        serial,
                        order: if action == 4 {
                            w::actions::TrackOrder::Shuffle { seed: serial }
                        } else {
                            w::actions::TrackOrder::Stored
                        },
                    },
                    w::actions::Destination::Temporary,
                    PreparedDestination::Temporary,
                    None,
                    false,
                );
            }
            3 => {
                let menu = self.table.actions.borrow().menu();
                let detail = self.detail.borrow().clone();
                if let (Some(menu), Some(detail)) = (menu, detail)
                    && let s::CaptureKind::SingleRow(track) = menu.kind
                {
                    if self.enqueue(
                        Client::Actions,
                        Route::Mutation(-1),
                        w::Request::RemoveOne {
                            stamp: detail.stamp,
                            track,
                        },
                    ) {
                        self.table.actions.borrow_mut().dismiss();
                    } else {
                        self.error("Another collection action is pending.");
                    }
                }
            }
            _ => (),
        }
    }
    fn row_intent(&self, intent: PressIntent, x: f32, y: f32) {
        if self.closing.get() {
            return;
        }
        if matches!(intent.action, 1 | 3 | 4 | 11 | 12) {
            let Some(scope) = self.table.live.get() else {
                return;
            };
            if intent.scope != TableBinding::scope_key(scope) {
                self.error("The source table changed.");
                return;
            }
            let source = if matches!(intent.action, 4 | 11 | 12) {
                interaction_actions::SourceSelector::CheckedTracks { scope }
            } else {
                let Some(track) = intent.track else { return };
                interaction_actions::SourceSelector::TrackRow { scope, track }
            };
            let action = match intent.action {
                1 | 4 => interaction_actions::InteractionAction::Destination,
                3 | 11 => interaction_actions::InteractionAction::Play,
                _ => interaction_actions::InteractionAction::Shuffle,
            };
            // A playlist detail row also offers removal from this playlist.
            if intent.action == 1
                && let Some(track) = intent.track
                && self.view.upgrade().is_some_and(|view| view.get_section() == 4)
            {
                if let Err(error) = self.table.open_detail_row_menu(track, (x, y)) {
                    self.error(format!("Playlist row actions are not available: {error:?}"));
                }
                return;
            }
            if let interaction_actions::SourceSelector::TrackRow { track, .. } = source
                && action == interaction_actions::InteractionAction::Play
            {
                let (Some(view), Some(document)) =
                    (self.view.upgrade(), self.table.accepted_document())
                else {
                    return;
                };
                self.suspend_keyboard();
                self.request_row_play(
                    &view,
                    interaction_binding::RowPlay {
                        scope,
                        track,
                        document,
                        epoch: self.app.transport_intent_epoch(),
                    },
                );
                return;
            }
            self.request_ui_interaction(
                source,
                action,
                if intent.track.is_some() { 100 } else { 200 },
                self.table.accepted_document(),
            );
            return;
        }
        let Some(track) = intent.track else { return };
        let Some(view) = self.view.upgrade() else {
            return;
        };
        if intent.action == 2 {
            if view.get_section() == 0 || self.fields.enabled.get() {
                if let Some(stamp) = self.table.live.get() {
                    let page = PageStamp {
                        query_generation: stamp.token.query_epoch(),
                        db_generation: stamp.library_revision,
                    };
                    match self.app.begin_row(false).and_then(|ticket| {
                        if self.fields.enabled.get() {
                            self.fields
                                .display
                                .borrow()
                                .stamp()
                                .ok_or(kouphonic::application::CommandAdmission::Superseded)
                                .and_then(|stamp| self.app.try_field_row(ticket, track, stamp))
                        } else {
                            self.app.try_row(ticket, track, page)
                        }
                    }) {
                        Ok(_) => {
                            if view.get_section() == 4 {
                                view.set_detail_selected(intent.index);
                            } else {
                                view.set_selected_index(intent.index);
                            }
                        }
                        Err(error) => {
                            self.error(format!("Song selection was not admitted: {error:?}"))
                        }
                    }
                }
            } else {
                view.set_detail_selected(intent.index);
            }
        }
    }
    fn retire_keyboard(&self) {
        self.keyboard_navigation.set(
            self.keyboard_navigation
                .get()
                .checked_add(1)
                .expect("Keyboard navigation identity exhausted"),
        );
        self.suspend_keyboard();
    }
    // Native hiding cancels unfinished input while retaining this visit's
    // captured modal return origin. Actual navigation still renews it above.
    fn suspend_keyboard(&self) {
        let admission = self.keyboard.borrow_mut().retire();
        if let Some(KeyboardAdmission::Activate { intent, .. }) = admission {
            assert!(self.keyboard_retirement.borrow().is_none());
            *self.keyboard_retirement.borrow_mut() = Some(KeyboardRetirement {
                ticket: intent.ticket(),
                command: Some(Box::new(QueueCommand::PreparationRetired(intent))),
                error: None,
            });
        }
    }
    fn keyboard_context(&self, view: &MainWindow) -> Option<KeyboardContext> {
        let stamp = self.table.live.get()?;
        (view.get_table_scope() == TableBinding::scope_key(stamp)).then(|| KeyboardContext {
            scope: TableBinding::scope_key(stamp),
            navigation: format!(
                "k:{}:{}",
                self.keyboard_navigation.get(),
                view.get_section()
            ),
        })
    }
    fn keyboard_eligible(&self, view: &MainWindow) -> bool {
        view.get_ready()
            && !view.get_closing()
            && !self.closing.get()
            && !self.fatal_sql.get()
            && !view.get_sort_pending()
            && !view.get_collection_modal()
            && !view.get_eq_visible()
            && !view.get_metadata_dialog_open()
            && !view.get_source_confirm_open()
            && !view.get_track_table_busy()
            && ((view.get_section() == 0 && view.get_songs_visible())
                || (view.get_section() == 4 && view.get_detail_available()))
    }
    fn keyboard_request(&self, index: i32, action: i32, scope: &str, publication: &str) {
        self.retire_keyboard();
        let Some(view) = self.view.upgrade() else {
            return;
        };
        let Some(context) = self.keyboard_context(&view) else {
            return;
        };
        let model = if view.get_section() == 4 {
            &self.detail_model
        } else {
            &self.songs
        };
        if !self.keyboard_eligible(&view)
            || scope != context.scope
            || publication != view.get_table_display().as_str()
            || index < 0
            || index as usize
                >= if self.fields.enabled.get() {
                    self.fields.rows.row_count()
                } else {
                    model.row_count()
                }
            || !matches!(action, 2 | 3)
        {
            return;
        }
        let admission = if action == 2 {
            self.app.begin_row(false).map(KeyboardAdmission::Select)
        } else if self.row_play_in_progress() {
            let Some(document) = self.table.capture_document() else {
                return;
            };
            self.discard_row_play();
            self.supersede_row_play_capture();
            Ok(KeyboardAdmission::DeferredPlay {
                document,
                epoch: self.app.transport_intent_epoch(),
            })
        } else if !self.interaction_busy()
            && self.action.borrow().is_none()
            && self.keyboard_retirement.borrow().is_none()
        {
            let document = self.table.capture_document();
            self.app
                .begin_queue_preparation(PreparedDestination::Temporary)
                .map(|intent| KeyboardAdmission::Activate { intent, document })
        } else {
            return;
        };
        match admission {
            Ok(admission) => {
                #[cfg(test)]
                match &admission {
                    KeyboardAdmission::Select(ticket) => {
                        self.keyboard_row_ticket.set(Some(*ticket))
                    }
                    KeyboardAdmission::Activate { intent, .. } => {
                        self.keyboard_preparation_ticket.set(Some(intent.ticket()))
                    }
                    KeyboardAdmission::DeferredPlay { .. } => {}
                }
                let target = KeyboardTarget {
                    context,
                    index,
                    action: if action == 2 {
                        KeyboardAction::Select
                    } else {
                        KeyboardAction::Activate
                    },
                };
                if let Err(KeyboardAdmission::Activate { intent, .. }) =
                    self.keyboard.borrow_mut().begin(target, admission)
                {
                    // Context is bounded by host formatting. Preserve any refused grant.
                    *self.keyboard_retirement.borrow_mut() = Some(KeyboardRetirement {
                        ticket: intent.ticket(),
                        command: Some(Box::new(QueueCommand::PreparationRetired(intent))),
                        error: None,
                    });
                }
                self.advance_keyboard(&view);
            }
            Err(error) => self.error(format!("Keyboard action was not admitted: {error:?}")),
        }
    }
    fn advance_keyboard(&self, view: &MainWindow) {
        if self.keyboard.borrow().target().is_none() {
            return;
        }
        if !self.keyboard_eligible(view) {
            self.retire_keyboard();
            return;
        }
        let Some(context) = self.keyboard_context(view) else {
            self.retire_keyboard();
            return;
        };
        let index = self.keyboard.borrow().target().unwrap().index;
        let scope = self.table.live.get().unwrap();
        let expected = PageStamp {
            query_generation: scope.token.query_epoch(),
            db_generation: scope.library_revision,
        };
        let model = if view.get_section() == 4 {
            &self.detail_model
        } else {
            &self.songs
        };
        let row = if self.fields.enabled.get() {
            self.fields
                .rows
                .handle(index as u64)
                .filter(|h| Some(h.stamp) == self.fields.display.borrow().stamp())
                .map(|h| (index, h.track))
        } else {
            model
                .identity(index)
                .filter(|(_, stamp)| *stamp == expected)
                .filter(|_| {
                    view.get_section() != 4
                        || self.dense.borrow().pages().iter().any(|page| {
                            page.stamp == scope
                                && index as u64 >= page.page.offset()
                                && (index as u64)
                                    < page.page.offset() + page.page.rows().len() as u64
                        })
                })
                .map(|(track, _)| (index, track))
        };
        let progress = self.keyboard.borrow_mut().advance(&context, row);
        match progress {
            KeyboardProgress::Pending => (),
            KeyboardProgress::Retired(admission) => {
                if let KeyboardAdmission::Activate { intent, .. } = admission {
                    *self.keyboard_retirement.borrow_mut() = Some(KeyboardRetirement {
                        ticket: intent.ticket(),
                        command: Some(Box::new(QueueCommand::PreparationRetired(intent))),
                        error: None,
                    });
                }
            }
            KeyboardProgress::Ready(ready) => match ready.admission {
                KeyboardAdmission::Select(ticket) => {
                    if view.get_section() == 4 && !self.fields.enabled.get() {
                        if self.app.snapshot().is_some_and(|snapshot| {
                            self.app.row_outcome(ticket, &snapshot).is_none()
                        }) {
                            view.set_detail_selected(ready.target.index);
                        }
                    } else {
                        match if self.fields.enabled.get() {
                            self.fields
                                .display
                                .borrow()
                                .stamp()
                                .ok_or(kouphonic::application::CommandAdmission::Superseded)
                                .and_then(|stamp| {
                                    self.app.try_field_row(ticket, ready.track, stamp)
                                })
                        } else {
                            self.app.try_row(ticket, ready.track, expected)
                        } {
                            Ok(_) => view.set_selected_index(ready.target.index),
                            Err(error) => self
                                .error(format!("Keyboard selection was not admitted: {error:?}")),
                        }
                    }
                }
                KeyboardAdmission::DeferredPlay { document, epoch } => self.request_row_play(
                    view,
                    interaction_binding::RowPlay {
                        scope,
                        track: ready.track,
                        document,
                        epoch,
                    },
                ),
                KeyboardAdmission::Activate { intent, document } => {
                    // Driver checks the original preparation freshness before SQL/publication.
                    *self.action.borrow_mut() = Some(
                        Driver::new(
                            intent,
                            Input::Track {
                                scope: scope.token,
                                track: ready.track,
                            },
                            w::actions::Destination::Temporary,
                        )
                        .with_track_capture_document(document),
                    );
                    self.action_dialog.set(None);
                    self.action_queue_create.set(false);
                    self.action_transferred.set(false);
                    view.set_collection_busy(true);
                }
            },
        }
    }
    fn advance_keyboard_retirement(&self) {
        let command = self
            .keyboard_retirement
            .borrow_mut()
            .as_mut()
            .filter(|owner| owner.error.is_none())
            .and_then(|owner| owner.command.take());
        if let Some(command) = command
            && let Err((reason, command)) = self.app.retry_queue_preparation(*command)
        {
            let mut owner = self.keyboard_retirement.borrow_mut();
            let owner = owner.as_mut().expect("Original keyboard retirement owner");
            owner.command = Some(command);
            if !matches!(
                reason,
                kouphonic::application::CommandAdmission::Busy
                    | kouphonic::application::CommandAdmission::Full
            ) {
                owner.error = Some(format!(
                    "Keyboard preparation return was refused: {reason:?}. Original ownership is preserved."
                ));
            }
        }
    }
    fn start_action(
        &self,
        input: Input,
        destination: w::actions::Destination,
        prepared: PreparedDestination,
        dialog: Option<i32>,
        queue_create: bool,
    ) {
        if self.action.borrow().is_some() || self.interaction_busy() {
            self.error("Another prepared action is pending.");
            if queue_create && let Some(view) = self.view.upgrade() {
                view.invoke_queue_create_result(false);
            }
            if let (Some(view), Some(serial)) = (self.view.upgrade(), dialog) {
                view.invoke_playlist_dialog_outcome(
                    serial,
                    false,
                    "Another prepared action is pending.".into(),
                );
            }
            return;
        }
        if let Some(view) = self.view.upgrade() {
            TableBinding::retire_before(&view);
            view.set_track_table_busy(true);
            view.set_collection_busy(true);
        }
        match self.app.begin_queue_preparation(prepared) {
            Ok(intent) => {
                *self.action.borrow_mut() = Some(Driver::new(intent, input, destination));
                self.action_dialog.set(dialog);
                self.action_queue_create.set(queue_create);
                self.action_transferred.set(false);
            }
            Err(error) => {
                self.error(format!("Preparation was not admitted: {error:?}"));
                if queue_create && let Some(view) = self.view.upgrade() {
                    view.invoke_queue_create_result(false);
                }
                if let (Some(view), Some(serial)) = (self.view.upgrade(), dialog) {
                    view.invoke_playlist_dialog_outcome(
                        serial,
                        false,
                        "Preparation was not admitted.".into(),
                    );
                }
            }
        }
    }
    fn queue_destination(&self, destination: Destination) {
        if self.interaction_busy() {
            self.error("Another captured action is pending.");
            return;
        }
        if self.action.borrow().is_some() {
            self.error("Another prepared action is pending.");
            if matches!(destination, Destination::Create(_))
                && let Some(view) = self.view.upgrade()
            {
                view.invoke_queue_create_result(false);
            }
            return;
        }
        let Some(source) = self.source.borrow().clone() else {
            if matches!(destination, Destination::Create(_))
                && let Some(view) = self.view.upgrade()
            {
                view.invoke_queue_create_result(false);
            }
            return;
        };
        if let Source::Groups { capture } = &source
            && !self.groups.borrow().owns_capture(*capture)
        {
            self.error("The captured groups changed; request a fresh action.");
            return;
        }
        let (target, prepared, created) = match destination {
            Destination::Existing(stamp) => (
                w::actions::Destination::Append(stamp),
                PreparedDestination::Append(stamp),
                false,
            ),
            Destination::Create(name) => (
                w::actions::Destination::CreateQueue(name),
                PreparedDestination::CreateQueue,
                true,
            ),
        };
        let input = match source {
            Source::Groups { capture } => Input::CapturedGroups {
                capture,
                order: w::actions::TrackOrder::Stored,
            },
            Source::Track { capture, serial } => Input::MenuTrack { capture, serial },
            Source::Playlists { capture } => Input::CapturedPlaylists {
                capture,
                order: PlaylistOrder::Stored,
            },
        };
        self.start_action(input, target, prepared, None, created);
        if self.action.borrow().is_some() {
            if let Input::CapturedGroups { capture, .. } = input
                && let Err(error) = self.groups.borrow_mut().handoff(capture)
            {
                self.error(error);
            }
            self.source.borrow_mut().take();
            self.staging.borrow_mut().take();
        }
    }
    fn dismiss_source(&self) {
        if self.action.borrow().is_some() {
            return;
        }
        let source = self.source.borrow_mut().take();
        match source {
            Some(Source::Groups { .. }) => self.groups.borrow_mut().dismiss_capture(),
            Some(Source::Track { .. }) => self.table.actions.borrow_mut().dismiss(),
            Some(Source::Playlists { capture }) => {
                if let Some(stage) = self.staging.borrow_mut().as_mut() {
                    stage.capture = Some(capture);
                    stage.retiring = true;
                }
            }
            None => {}
        }
        if let Some(view) = self.view.upgrade() {
            view.set_queue_source_capture("".into());
        }
    }
    fn playlist_action(&self, action: PlaylistAction, token: &str, revision: &str, bulk: bool) {
        if self.interaction_busy() {
            self.error("Another captured action is pending.");
            return;
        }
        if !self.revision_matches(revision) {
            return;
        }
        let scope = self.selection.borrow().scope();
        let Some(scope) = scope else { return };
        let kind = if bulk {
            if self.selection.borrow().busy() || self.selection.borrow().checked_count() == 0 {
                return;
            }
            p::CaptureKind::Checked
        } else {
            let Some(row) = self.lookup(token, revision, false) else {
                return;
            };
            let CollectionId::Playlist(id) = row.stamp.id else {
                return;
            };
            p::CaptureKind::SingleRow(id)
        };
        match action {
            PlaylistAction::Delete => {
                let row = if bulk {
                    None
                } else {
                    self.lookup(token, revision, false)
                };
                self.prepare_delete(row);
            }
            PlaylistAction::AddQueue | PlaylistAction::AddPlaylist => {
                if self.staging.borrow().is_some() || self.action.borrow().is_some() {
                    self.error("Another captured action is pending.");
                    return;
                }
                if let Some(view) = self.view.upgrade() {
                    TableBinding::retire_before(&view);
                    view.set_track_table_busy(true);
                    view.set_collection_busy(true);
                }
                *self.staging.borrow_mut() = Some(Staging {
                    action,
                    scope,
                    kind,
                    capture: None,
                    ready: false,
                    retiring: false,
                    halted: false,
                    unresolved_capture: false,
                    error: None,
                    recovery: TerminalRecovery::default(),
                });
            }
            PlaylistAction::Play | PlaylistAction::Shuffle => {
                let order = if action == PlaylistAction::Shuffle {
                    PlaylistOrder::Shuffle {
                        seed: self.bump() ^ 0x9e3779b97f4a7c15,
                    }
                } else {
                    PlaylistOrder::Stored
                };
                self.start_action(
                    Input::Playlists { scope, kind, order },
                    w::actions::Destination::Temporary,
                    PreparedDestination::Temporary,
                    None,
                    false,
                );
            }
        }
    }
    fn prepare_delete(&self, row: Option<CollectionRow>) {
        if self.interaction_busy() {
            self.error("Another captured action is pending.");
            return;
        }
        if let Some(row) = row.as_ref()
            && let Some(view) = self.view.upgrade()
            && view.get_section() == 4
        {
            if self.detail_delete.borrow().is_some() {
                return;
            }
            let epoch = self.bump();
            *self.detail_delete.borrow_mut() = Some(DetailDeleteIntent {
                stamp: row.stamp,
                name: row.name.clone(),
                epoch: self.detail_epoch.get(),
                scope_epoch: epoch,
                table_scope: view.get_table_scope().to_string(),
            });
            // Reuse the original Selection owner, after its old scope retires.
            // This scope has no overview checks and grants only this intent.
            self.selection
                .borrow_mut()
                .replace_detail_scope(row.stamp, row.name.clone(), epoch);
            view.set_track_table_busy(true);
            view.set_collection_busy(true);
            return;
        }
        let Some(scope) = self.selection.borrow().scope() else {
            self.error("Playlist selection is not ready.");
            return;
        };
        let current_detail = self.detail.borrow().as_ref().map(|r| r.stamp.id);
        let deleted_detail = row.as_ref().filter(|r| {
            Some(r.stamp.id) == current_detail && self.view.upgrade().is_some_and(|v| v.get_section() == 4)
        }).map(|r| DetailDeleteCaption { stamp: r.stamp, name: r.name.clone() });
        let kind = match row {
            Some(row) => match row.stamp.id {
                CollectionId::Playlist(id) => p::CaptureKind::SingleRow(id),
                _ => return,
            },
            None => p::CaptureKind::Checked,
        };
        if let Err(error) = self.deletion.borrow_mut().prepare(scope, kind) {
            self.error(error);
            return;
        }
        if let Some(view) = self.view.upgrade() {
            TableBinding::retire_before(&view);
            view.set_track_table_busy(true);
            view.set_collection_busy(true);
        }
        self.delete_opened.set(false);
        self.delete_reported.set(false);
        *self.delete_detail.borrow_mut() = deleted_detail;
        self.delete_dialog_serial.set(None);
    }
    fn advance_detail_delete(&self, view: &MainWindow) {
        let pending = self.detail_delete.borrow();
        let Some(intent) = pending.as_ref() else {
            return;
        };
        let valid = !self.closing.get()
            && view.get_section() == 4
            && self.detail_epoch.get() == intent.epoch
            && view.get_table_scope().as_str() == intent.table_scope
            && self
                .detail
                .borrow()
                .as_ref()
                .is_some_and(|row| row.stamp == intent.stamp && row.name == intent.name);
        if !valid || self.selection.borrow().error().is_some() {
            drop(pending);
            self.detail_delete.borrow_mut().take();
            self.selection.borrow_mut().navigate();
            return;
        }
        let Some(scope) = self.selection.borrow().scope().filter(|scope| {
            scope.query_epoch == intent.scope_epoch && scope.display_epoch == intent.scope_epoch
        }) else {
            return;
        };
        let stamp = intent.stamp;
        let name = intent.name.clone();
        drop(pending);
        self.detail_delete.borrow_mut().take();
        match self.deletion.borrow_mut().prepare_single(scope, stamp) {
            Ok(()) => {
                TableBinding::retire_before(view);
                self.delete_opened.set(false);
                self.delete_reported.set(false);
                *self.delete_detail.borrow_mut() = Some(DetailDeleteCaption { stamp, name });
                self.delete_dialog_serial.set(None);
            }
            Err(error) => self.error(error),
        }
    }
    fn member_count_current(&self, view: &MainWindow, stamp: CollectionStamp, epoch: u64) -> bool {
        !self.closing.get()
            && view.get_section() == 1
            && stamp.library_revision == self.library_revision.get()
            && self.catalog.borrow().incarnation() == epoch
            && self
                .catalog
                .borrow()
                .page()
                .is_some_and(|p| p.rows.iter().any(|r| r.stamp == stamp))
    }
    fn fail_member_count(&self, stamp: CollectionStamp) {
        self.member_count_scan.set(None);
        let mut failed = self.member_count_failed.borrow_mut();
        if failed.len() < 128 && !failed.contains(&stamp) {
            failed.push(stamp);
        }
    }
    fn submit_dialog(
        &self,
        action: PlaylistSubmission,
        serial: i32,
        target: &str,
        name: &str,
        revision: &str,
        source: &str,
    ) {
        let Some(view) = self.view.upgrade() else {
            return;
        };
        if self.closing.get()
            || !view.get_playlist_dialog_pending()
            || view.get_playlist_dialog_serial() != serial
            || self.dialog_revision.borrow().as_str() != revision
        {
            return;
        }
        let dialog = self.dialog.borrow().clone();
        let name = if matches!(
            action,
            PlaylistSubmission::Delete | PlaylistSubmission::Append
        ) {
            None
        } else {
            let Some(normalized) = super::playlist_presentation::normalized_name(name) else {
                view.invoke_playlist_dialog_outcome(
                    serial,
                    false,
                    "Enter a nonblank name of at most 128 characters.".into(),
                );
                return;
            };
            match CollectionName::new(normalized) {
                Ok(name) => Some(name),
                Err(error) => {
                    view.invoke_playlist_dialog_outcome(serial, false, error.to_string().into());
                    return;
                }
            }
        };
        match (dialog, action) {
            (Some(Dialog::Create), PlaylistSubmission::Create) => {
                if !self.enqueue(
                    Client::Actions,
                    Route::Mutation(serial),
                    w::Request::CreatePlaylist(name.unwrap()),
                ) {
                    view.invoke_playlist_dialog_outcome(
                        serial,
                        false,
                        "Another collection request is pending.".into(),
                    );
                }
            }
            (Some(Dialog::Rename(stamp)), PlaylistSubmission::Rename) if key(stamp) == target => {
                if !self.enqueue(
                    Client::Actions,
                    Route::Mutation(serial),
                    w::Request::Rename {
                        stamp,
                        name: name.unwrap(),
                    },
                ) {
                    view.invoke_playlist_dialog_outcome(
                        serial,
                        false,
                        "Another collection request is pending.".into(),
                    );
                }
            }
            (
                Some(Dialog::CapturedDestination(menu)),
                PlaylistSubmission::Append | PlaylistSubmission::CreateAndAppend,
            ) if source == format!("captured:{menu}") => {
                let input = match self.source.borrow().as_ref() {
                    Some(Source::Groups { capture })
                        if self.groups.borrow().owns_capture(*capture) =>
                    {
                        Some(Input::CapturedGroups {
                            capture: *capture,
                            order: w::actions::TrackOrder::Stored,
                        })
                    }
                    Some(Source::Playlists { capture })
                        if self.staging.borrow().as_ref().is_some_and(|s| {
                            s.capture == Some(*capture) && s.ready && !s.retiring
                        }) =>
                    {
                        Some(Input::CapturedPlaylists {
                            capture: *capture,
                            order: PlaylistOrder::Stored,
                        })
                    }
                    _ => None,
                };
                let Some(input) = input else {
                    view.invoke_playlist_dialog_outcome(
                        serial,
                        false,
                        "The captured songs are no longer available.".into(),
                    );
                    return;
                };
                let (destination, prepared) = if action == PlaylistSubmission::CreateAndAppend {
                    (
                        w::actions::Destination::CreatePlaylist(name.unwrap()),
                        PreparedDestination::CreatePlaylist,
                    )
                } else {
                    let Some(row) = self.lookup(target, revision, true) else {
                        view.invoke_playlist_dialog_outcome(
                            serial,
                            false,
                            "The destination changed.".into(),
                        );
                        return;
                    };
                    (
                        w::actions::Destination::Append(row.stamp),
                        PreparedDestination::Append(row.stamp),
                    )
                };
                self.start_action(input, destination, prepared, Some(serial), false);
                if self.action.borrow().is_some() {
                    if let Input::CapturedGroups { capture, .. } = input
                        && let Err(error) = self.groups.borrow_mut().handoff(capture)
                    {
                        self.error(error);
                    }
                    self.source.borrow_mut().take();
                    self.staging.borrow_mut().take();
                }
            }
            (
                Some(Dialog::Destination(menu)),
                PlaylistSubmission::Append | PlaylistSubmission::CreateAndAppend,
            ) if source == format!("track-menu:{menu}") => {
                let capture = match self
                    .table
                    .actions
                    .borrow()
                    .target(menu, Action::AddPlaylist)
                {
                    Ok(token) => token,
                    Err(_) => {
                        view.invoke_playlist_dialog_outcome(
                            serial,
                            false,
                            "The captured songs are no longer available.".into(),
                        );
                        return;
                    }
                };
                let (destination, prepared) = if action == PlaylistSubmission::CreateAndAppend {
                    (
                        w::actions::Destination::CreatePlaylist(name.unwrap()),
                        PreparedDestination::CreatePlaylist,
                    )
                } else {
                    let Some(row) = self.lookup(target, revision, true) else {
                        view.invoke_playlist_dialog_outcome(
                            serial,
                            false,
                            "The destination changed.".into(),
                        );
                        return;
                    };
                    (
                        w::actions::Destination::Append(row.stamp),
                        PreparedDestination::Append(row.stamp),
                    )
                };
                self.start_action(
                    Input::MenuTrack {
                        capture,
                        serial: menu,
                    },
                    destination,
                    prepared,
                    Some(serial),
                    false,
                );
            }
            (Some(Dialog::Delete(handle)), PlaylistSubmission::Delete)
                if source == handle && target == handle =>
            {
                match self.deletion.borrow_mut().confirm() {
                    Ok(()) => self.delete_dialog_serial.set(Some(serial)),
                    Err(error) => view.invoke_playlist_dialog_outcome(serial, false, error.into()),
                }
            }
            _ => view.invoke_playlist_dialog_outcome(
                serial,
                false,
                "The dialog context changed.".into(),
            ),
        }
    }
    fn dismiss_dialog(&self, source: &str) {
        let dialog = self.dialog.borrow_mut().take();
        match dialog {
            Some(Dialog::CapturedDestination(serial)) if source == format!("captured:{serial}") => {
                self.dismiss_source()
            }
            Some(Dialog::Destination(serial)) if source == format!("track-menu:{serial}") => {
                self.dismiss_source()
            }
            Some(Dialog::Delete(handle)) if source == handle => self.deletion.borrow_mut().cancel(),
            _ => (),
        }
        self.destinations.borrow_mut().clear();
        if let Some(view) = self.view.upgrade() {
            view.set_playlist_destinations(ModelRc::default());
        }
    }
    #[cfg(test)]
    fn completion(&self, view: &MainWindow, completion: CollectionCompletion) {
        let snapshot = self.app.snapshot();
        self.completion_snapshot(view, completion, snapshot.as_ref());
    }
    fn completion_snapshot(
        &self,
        view: &MainWindow,
        completion: CollectionCompletion,
        snapshot: Option<&ApplicationSnapshot>,
    ) {
        let current_catalog = !completion.control && self.pending.borrow().iter().any(|p| {
            p.client == completion.client && p.local == completion.local_ticket
                && (matches!(p.route, Route::FieldCatalog(stamp) if self.group_catalog_current(view, stamp)) || matches!(p.route,Route::ValueGroup(_)))
        });
        if current_catalog
            && completion.admission.is_none()
            && completion.result.is_ok()
            && snapshot.is_none()
        {
            // Keep the original charged Reply and its pending client slot.
            // Contention is not stale authority or a terminal read failure.
            let mut slot = self.catalog_completion.borrow_mut();
            if slot.is_none() {
                *slot = Some(completion);
            } else {
                self.error("Duplicate deferred catalog completion; original reply remains owned.");
            }
            return;
        }
        #[cfg(feature = "row-input-diagnostics")]
        self.row_diagnostic_completion(&completion);
        if completion.control {
            if !self
                .control
                .borrow()
                .as_ref()
                .is_some_and(|p| p.local == completion.local_ticket)
            {
                self.error("Unowned collection receipt reply.");
                return;
            }
            let pending = self.control.borrow_mut().take().unwrap();
            self.observe_error(ErrorOwner::Receipt, None);
            let retained = !self.deletion.borrow().close_ready();
            match completion.result {
                Ok(Payload::DeleteRecord(receipt)) => {
                    if let Err(error) = self
                        .deletion
                        .borrow_mut()
                        .accept_record(pending.original, receipt)
                    {
                        self.owner_failed(ErrorOwner::Deletion, error);
                    }
                }
                Err(error) => {
                    let _ = self.deletion.borrow_mut().failed(pending.original, &error);
                    self.owner_failed(ErrorOwner::Deletion, error.to_string());
                }
                _ => self.error("Unexpected collection receipt response."),
            };
            if retained && self.deletion.borrow().close_ready() {
                self.owner_released(ReleaseOwner::Deletion);
            }
            return;
        }
        let pending = {
            let mut pending = self.pending.borrow_mut();
            pending
                .iter()
                .position(|p| p.client == completion.client && p.local == completion.local_ticket)
                .map(|i| pending.remove(i))
        };
        let Some(pending) = pending else {
            self.error("Unowned collection reply; no mutation is replayed.");
            return;
        };
        let current_content_reply = matches!(pending.route, Route::FieldDisplay(local)
            if self.fields.display.borrow().reply_current(local));
        #[cfg(feature = "row-input-diagnostics")]
        nt::record(nt::Kind::Consumed,completion.diagnostic_worker_request,[completion.client as u64,completion.local_ticket,0,0]);
        if completion.admission.is_some() {
            self.not_admitted(pending.route);
            return;
        }
        let payload = match completion.result {
            Ok(payload) => payload,
            Err(error) => {
                self.failed_outcome(
                    view,
                    pending.route,
                    &error,
                    completion.policy,
                    completion.reclaim_rolled_back,
                );
                return;
            }
        };
        #[cfg(test)]
        self.observe_reclamation(&payload);
        let deletion_retained = !self.deletion.borrow().close_ready();
        let result: Result<(), String> = (|| match (pending.route, payload) {
            (Route::Groups(local), Payload::Dynamic(reply)) => {
                let w::Response::GroupsSelection(response) =
                    reply.result().map_err(|e| e.to_string())?
                else {
                    self.groups.borrow_mut().protocol_failure(
                        "Unexpected group-selection reply; original ownership is preserved.",
                    );
                    return Err("Unexpected group-selection reply".into());
                };
                let page = self.groups.borrow_mut().accept(local, response)?;
                if page
                    && let g::Response::PageChecks { checks, len, proof } = response
                    && let Err(error) = self.fields.browser.borrow().checks_for_page(*proof, &checks[..*len])
                {
                    self.groups.borrow_mut().protocol_failure(&error);
                    return Err(error);
                }
                Ok(())
            }
            (Route::Action(local), Payload::Dynamic(reply)) => {
                let w::Response::GroupsSelection(response) =
                    reply.result().map_err(|e| e.to_string())?
                else {
                    return Err("Unexpected group-action reply".into());
                };
                self.action
                    .borrow_mut()
                    .as_mut()
                    .ok_or("Missing action owner")?
                    .groups(local, response)
            }
            (Route::QueueDisplay(local), payload) => self
                .queue_display
                .accept(local, payload)
                .map_err(str::to_owned),
            (Route::Table(local, changed), Payload::Selection(response)) => {
                let current = self
                    .table
                    .actions
                    .borrow()
                    .reply_current(local)
                    .map_err(|error| format!("{error:?}"))?
                    && self.table.presentation_current();
                if let s::Response::Rebound(summary) = &response {
                    return self.accept_width_rebound(view, local, *summary, current);
                }
                self.table.accept(view, local, &response)?;
                if !current {
                    return Ok(());
                }
                if let s::Response::Scope {
                    token,
                    library_revision,
                } = response
                {
                    if self.table.actions.borrow().scope() == Some(token) {
                        let collection =
                            self.scope_source
                                .borrow()
                                .as_ref()
                                .and_then(|source| match source {
                                    s::Source::Members { stamp, .. } => Some(*stamp),
                                    _ => None,
                                });
                        let stamp = s::ScopeStamp {
                            token,
                            library_revision,
                            collection,
                        };
                        self.table.adopt_scope(view, stamp);
                        self.art.borrow_mut().rebind(Some(stamp));
                        self.summary_dirty.set(true);
                        self.checked.set(0);
                        self.table_total.set(None);
                        if self.fields.enabled.get() {
                            self.bind_field_display(view, stamp)?;
                        } else if collection.is_some() {
                            self.dense.borrow_mut().bind(stamp, self.detail_order.get());
                        }
                    }
                } else if let s::Response::All { stamp, progress } = response {
                    if self.table.live.get() == Some(stamp) {
                        self.checked.set(progress.checked_count);
                        self.table_total.set(progress.total);
                        self.summary_dirty.set(true);
                    }
                } else if let s::Response::Click { range_pending } = response {
                    self.summary_dirty.set(true);
                    if !range_pending {
                        if let Some((track, checked)) = changed {
                            self.table.publish_check(view, track, checked);
                        } else {
                            // Exact ordered range intent already projected its
                            // realized members. Its final original ACK must not
                            // erase a newer point overlay or retire another press.
                            // The authoritative Summary still reconciles counts.
                        }
                    }
                }
                Ok(())
            }
            (Route::Summary(expected), Payload::Selection(s::Response::Summary(summary))) => {
                if self.table.live.get() == Some(expected) && summary.stamp == expected {
                    self.checked.set(summary.checked_count);
                    self.table.accept_count(summary.checked_count);
                    self.table_total.set(summary.total_count);
                    self.table.summary_current.set(true);
                    if summary.checked_count == 0 && !summary.range_pending {
                        self.visible_key.borrow_mut().clear();
                    }
                    view.set_table_has_checked(summary.checked_count > 0);
                    view.set_table_footer(
                        format!(
                            "{} checked{}",
                            summary.checked_count,
                            if summary.range_pending || summary.all_pending {
                                " — selecting…"
                            } else {
                                ""
                            }
                        )
                        .into(),
                    );
                }
                Ok(())
            }
            (Route::Point(expected, track), Payload::Selection(s::Response::Point(point))) => {
                if self.table.live.get() == Some(expected)
                    && point.track == track
                    && !self.table.actions.borrow().all_pending()
                {
                    self.table.publish_read(view, track, point.checked);
                }
                Ok(())
            }
            (Route::FieldDisplay(local), Payload::Dynamic(reply)) => {
                self.accept_field_reply(view, local, reply)
            }
            (Route::FieldDisplay(local), Payload::Selection(response)) => {
                let result=self.fields.display.borrow_mut().accept_selection(local, &response);
                #[cfg(feature = "row-input-diagnostics")]
                if result.is_ok() && current_content_reply
                    && let s::Response::Progress(p)=&response && p.complete {
                    nt::record(nt::Kind::PrepareComplete,completion.diagnostic_worker_request,[p.rows,p.checked,p.inspected as u64,0]);
                }
                result
            },
            (Route::ValueGroup(visit), Payload::OptionalNumber(group)) => { self.accept_value_group(view,visit,group,snapshot); Ok(()) },
            (Route::FieldCatalog(stamp), Payload::Dynamic(reply)) => {
                self.accept_group_reply_snapshot(view, stamp, &reply, snapshot)
            }
            (Route::Dense(local), Payload::Selection(response)) => self
                .dense
                .borrow_mut()
                .accept_selection(local, &response)
                .map_err(str::to_owned),
            (
                Route::Dense(local),
                Payload::Rich {
                    stamp,
                    page,
                    positions,
                    next_start,
                    inspected,
                },
            ) => self
                .dense
                .borrow_mut()
                .accept_rich(local, stamp, &page, &positions, next_start, inspected)
                .map_err(str::to_owned),
            (
                Route::Catalog(local, destination),
                Payload::Catalog {
                    revision,
                    next_after,
                    rows,
                },
            ) => {
                let mut pager = if destination {
                    self.destinations.borrow_mut()
                } else {
                    self.catalog.borrow_mut()
                };
                let before = pager.incarnation();
                let result = pager
                    .accept(local, revision, next_after, rows, completion.lease)
                    .map_err(str::to_owned);
                let invalidated = before != pager.incarnation();
                drop(pager);
                if invalidated && !destination {
                    self.counts_invalid.set(true);
                    self.refresh_catalog.set(true);
                }
                result
            }
            (Route::Selection(local), Payload::PlaylistsSelection(response)) => self
                .selection
                .borrow_mut()
                .accept(local, &response)
                .map_err(str::to_owned),
            (Route::Deletion(local), Payload::PlaylistsSelection(response)) => self
                .deletion
                .borrow_mut()
                .accept_response(local, &response)
                .map_err(str::to_owned),
            (Route::Action(local), Payload::Selection(response)) => self
                .action
                .borrow_mut()
                .as_mut()
                .ok_or_else(|| "Action owner is absent.".to_owned())?
                .selection(local, &response),
            (Route::Action(local), Payload::PlaylistsSelection(response)) => self
                .action
                .borrow_mut()
                .as_mut()
                .ok_or_else(|| "Action owner is absent.".to_owned())?
                .playlists(local, &response),
            (Route::Action(local), Payload::Action(response)) => self
                .action
                .borrow_mut()
                .as_mut()
                .ok_or_else(|| "Action owner is absent.".to_owned())?
                .action(local, &response),
            (Route::Action(local), Payload::Reclaimed(progress)) => self
                .action
                .borrow_mut()
                .as_mut()
                .ok_or_else(|| "Action owner is absent.".to_owned())?
                .generations_reclaimed(local, progress),
            (Route::Mutation(serial), Payload::Stamp(_) | Payload::Done) => {
                if serial >= 0
                    && pending.dialog_opening == Some(self.dialog_epoch.get())
                    && view.get_playlist_dialog_serial() == serial
                {
                    view.invoke_playlist_dialog_outcome(serial, true, "".into());
                    self.dialog.borrow_mut().take();
                }
                self.counts_invalid.set(true);
                self.refresh_catalog.set(true);
                self.detail_refresh.set(true);
                Ok(())
            }
            (Route::DetailSummary(id, epoch), Payload::Summary(row)) => {
                if self.detail_epoch.get() == epoch
                    && self
                        .detail
                        .borrow()
                        .as_ref()
                        .is_some_and(|d| d.stamp.id == id)
                {
                    if row.stamp.id == id
                        && row.stamp.library_revision == self.library_revision.get()
                    {
                        TableBinding::retire_before(view);
                        *self.detail.borrow_mut() = Some(detail_copy(&row));
                        view.set_detail_token(key(row.stamp).into());
                        view.set_detail_name(row.name.as_ref().into());
                        view.set_detail_available(true);
                        self.detail_refresh.set(false);
                        if view.get_section() == 4 {
                            self.scope_spec.borrow_mut().take();
                        }
                    } else {
                        self.detail_refresh.set(true);
                    }
                }
                Ok(())
            }
            (Route::MemberCount(stamp, epoch), payload) => {
                if !self.member_count_current(view, stamp, epoch) {
                    self.member_count_scan.set(None);
                    Ok(())
                } else {
                    match payload {
                        Payload::Scan(Some(token))
                            if token.stamp() == stamp && token.rank_track().is_none() =>
                        {
                            self.member_count_scan.set(Some(token));
                            Ok(())
                        }
                        Payload::ScanProgress { token, progress }
                            if token.stamp() == stamp && token.rank_track().is_none() =>
                        {
                            if progress.complete {
                                self.member_count_scan.set(None);
                                self.catalog
                                    .borrow_mut()
                                    .publish_count(stamp, progress.count);
                            } else {
                                self.member_count_scan.set(Some(token));
                            }
                            Ok(())
                        }
                        _ => {
                            self.fail_member_count(stamp);
                            Err("Playlist member count response differs.".into())
                        }
                    }
                }
            }
            (Route::Count(library, catalog), Payload::Number(count)) => {
                if library == self.library_revision.get()
                    && catalog == self.catalog.borrow().incarnation()
                {
                    self.playlist_total.set(Some(count));
                    view.set_playlist_total(count.min(i32::MAX as u64) as i32);
                } else {
                    self.count_dirty.set(true);
                }
                Ok(())
            }
            (Route::StageCapture, Payload::PlaylistsSelection(p::Response::Capture(capture))) => {
                if let Some(stage) = self.staging.borrow_mut().as_mut() {
                    stage.capture = Some(capture);
                    stage.ready = matches!(stage.kind, p::CaptureKind::SingleRow(_));
                }
                Ok(())
            }
            (
                Route::StageBuild,
                Payload::PlaylistsSelection(p::Response::Progress { complete, .. }),
            ) => {
                if let Some(stage) = self.staging.borrow_mut().as_mut() {
                    stage.ready = complete;
                }
                Ok(())
            }
            (Route::StageRetire, Payload::PlaylistsSelection(p::Response::Done)) => {
                self.staging.borrow_mut().take();
                self.source.borrow_mut().take();
                if !self.fatal_sql.get() {
                    self.selection.borrow_mut().action_retired();
                }
                self.owner_released(ReleaseOwner::Staging);
                Ok(())
            }
            _ => Err("Unexpected collection response; ownership is not replayed.".into()),
        })();
        if let Err(error) = result {
            if current_content_reply { self.fail_track_content(&error); }
            if matches!(pending.route, Route::Groups(_)) {
                self.groups.borrow_mut().protocol_failure(&error);
            }
            if matches!(
                pending.route,
                Route::StageCapture | Route::StageBuild | Route::StageRetire
            ) {
                // A protocol-mismatched successful payload is not proof that
                // accepted OpenCapture acquired nothing. Preserve its scope.
                if matches!(pending.route, Route::StageCapture)
                    && let Some(stage) = self.staging.borrow_mut().as_mut()
                {
                    stage.unresolved_capture = true;
                }
                self.stage_failed(&error);
            }
            self.route_failed(pending.route, error);
        }
        if deletion_retained && self.deletion.borrow().close_ready() {
            self.owner_released(ReleaseOwner::Deletion);
        }
    }
    fn not_admitted(&self, route: Route) {
        match route {
            Route::MemberCount(stamp, _) => self.fail_member_count(stamp),
            Route::Groups(local) => self.groups.borrow_mut().not_admitted(local),
            Route::Table(local, _) => {
                self.table.discard_intents();
                let _ = self.table.actions.borrow_mut().not_admitted(local);
                if self.fields.renewal.borrow_mut().take().is_some() {
                    self.table.actions.borrow_mut().leave();
                }
                self.scope_spec.borrow_mut().take();
            }
            Route::FieldDisplay(local) => {
                self.fields.display.borrow_mut().not_admitted(local);
            }
            Route::ValueGroup(_) => {},
            Route::FieldCatalog(stamp) => {
                if let Some(view) = self.view.upgrade() {
                    self.dispose_group_catalog(&view, stamp);
                }
            }
            Route::Dense(local) => {
                self.dense.borrow_mut().not_admitted(local);
            }
            Route::QueueDisplay(local) => self.queue_display.not_admitted(local),
            Route::Catalog(local, destination) => {
                if destination {
                    self.destinations.borrow_mut().not_admitted(local);
                } else {
                    self.catalog.borrow_mut().not_admitted(local);
                }
            }
            Route::Selection(local) => {
                let detail_open = self.detail_delete.borrow().as_ref().is_some_and(|i| {
                    self.selection
                        .borrow()
                        .pending_open_matches(local, i.scope_epoch)
                });
                let _ = self.selection.borrow_mut().not_admitted(local);
                if detail_open {
                    self.detail_delete.borrow_mut().take();
                    self.selection.borrow_mut().leave();
                    self.error(
                        "Playlist Delete scope was not admitted. Repeat the explicit action.",
                    );
                }
            }
            Route::Deletion(local) => {
                let _ = self.deletion.borrow_mut().not_admitted(local);
            }
            Route::Action(local) => {
                let ticket = self.action.borrow().as_ref().map(|action| action.ticket());
                if let Some(ticket) = ticket {
                    self.interaction_driver_not_admitted(ticket, local);
                }
                if let Some(action) = self.action.borrow_mut().as_mut() {
                    action.not_admitted(local);
                }
            }
            Route::Summary(_) => self.summary_dirty.set(true),
            Route::Count(..) => self.count_dirty.set(true),
            Route::DetailSummary(_, epoch) => {
                if self.detail_epoch.get() == epoch {
                    self.detail_refresh.set(true);
                }
            }
            Route::Mutation(serial) => {
                if serial >= 0
                    && let Some(view) = self.view.upgrade()
                {
                    view.invoke_playlist_dialog_outcome(
                        serial,
                        false,
                        "The collection request was not admitted. Repeat the explicit action."
                            .into(),
                    );
                }
            }
            Route::StageCapture | Route::StageBuild | Route::StageRetire => {
                self.stage_failed(
                    "Staging cleanup request was not admitted; retry cleanup explicitly.",
                );
            }
            _ => self.error("Collection request was not admitted; repeat the explicit action."),
        }
    }
    #[cfg(test)]
    fn failed(&self, view: &MainWindow, route: Route, error: &str) {
        self.failed_classified(view, route, error, None);
    }
    #[cfg(test)]
    fn failed_classified(
        &self,
        view: &MainWindow,
        route: Route,
        error: &str,
        policy: Option<kouphonic::collections::CollectionError>,
    ) {
        self.failed_outcome(view, route, error, policy, false);
    }
    fn failed_outcome(
        &self,
        view: &MainWindow,
        route: Route,
        error: &str,
        policy: Option<kouphonic::collections::CollectionError>,
        reclaim_rolled_back: bool,
    ) {
        #[cfg(test)]
        if self.reclaim_probe.get().is_some() {
            eprintln!("native06 root failure {route:?}: {error}");
        }
        match route {
            Route::MemberCount(stamp, _) => self.fail_member_count(stamp),
            Route::Groups(local) => {
                let current = self.groups.borrow().failure_current(local);
                let read = self.groups.borrow().failure_is_read(local);
                if !self.groups.borrow_mut().failed(local, error, policy) {
                    return;
                }
                if !current
                    || (read && policy == Some(kouphonic::collections::CollectionError::Stale))
                {
                    return;
                }
            }
            Route::Table(local, _) => {
                let read = self.table.actions.borrow().failure_is_read(local);
                let current = match self.table.actions.borrow_mut().failed(local) {
                    Ok(current) => current,
                    Err(protocol) => {
                        self.error(format!("Table failure ticket mismatch: {protocol:?}"));
                        return;
                    }
                };
                if !current || !self.table.presentation_current() {
                    if policy != Some(kouphonic::collections::CollectionError::Stale) {
                        self.route_failed(route, error);
                    }
                    return;
                }
                if read == Ok(true) && policy != Some(kouphonic::collections::CollectionError::Stale) {
                    self.fail_track_content(error);
                }
                self.fields.renewal.borrow_mut().take();
                self.table.leave(view);
                self.art.borrow_mut().rebind(None);
                self.scope_spec.borrow_mut().take();
                self.visible_key.borrow_mut().clear();
                if view.get_section() == 4 {
                    self.detail_refresh.set(true);
                }
                if read == Ok(true)
                    && policy == Some(kouphonic::collections::CollectionError::Stale)
                {
                    return;
                }
            }
            Route::FieldDisplay(local) => {
                let disposition = self.fields.display.borrow_mut().failed(local, error);
                match disposition {
                    Ok(false) if policy == Some(kouphonic::collections::CollectionError::Stale) => {
                        return;
                    }
                    Ok(true) if policy == Some(kouphonic::collections::CollectionError::Stale) => {
                        self.fields.display.borrow_mut().clear();
                        self.table.leave(view);
                        self.art.borrow_mut().rebind(None);
                        self.scope_spec.borrow_mut().take();
                        self.visible_key.borrow_mut().clear();
                        return;
                    }
                    Err(protocol) => {
                        self.error(protocol);
                        return;
                    }
                    _ => (),
                }
            }
            Route::ValueGroup(_) => {},
            Route::FieldCatalog(stamp) => {
                if !self.group_catalog_current(view, stamp) {
                    return;
                }
                if !self.fields.browser.borrow_mut().failed(stamp, error) {
                    return;
                }
                self.project_group_browser(view);
            }
            Route::Dense(local) => {
                let disposition = self.dense.borrow_mut().failed(local, error);
                match disposition {
                    Ok(true) => (),
                    Ok(false) => return,
                    Err(protocol) => {
                        self.error(protocol);
                        return;
                    }
                }
            }
            Route::QueueDisplay(local) => {
                if !self.queue_display.failed(local, error) {
                    return;
                }
            }
            Route::Catalog(local, destination) => {
                let result = if destination {
                    self.destinations.borrow_mut().failed(local, error)
                } else {
                    self.catalog.borrow_mut().failed(local, error)
                };
                match result {
                    Ok(true) => (),
                    Ok(false) => return,
                    Err(protocol) => {
                        self.error(protocol);
                        return;
                    }
                }
            }
            Route::Selection(local) => {
                let detail_open = self.detail_delete.borrow().as_ref().is_some_and(|i| {
                    self.selection
                        .borrow()
                        .pending_open_matches(local, i.scope_epoch)
                });
                let read = self.selection.borrow().failure_is_read(local);
                let refreshable = self.selection.borrow().failure_refreshable(local);
                let disposition =
                    self.selection
                        .borrow_mut()
                        .failed_reclaim(local, error, reclaim_rolled_back);
                if detail_open && matches!(disposition, Ok(true)) {
                    self.detail_delete.borrow_mut().take();
                    self.selection.borrow_mut().leave();
                    self.error(format!(
                        "Playlist Delete scope failed: {error}. Repeat the explicit action."
                    ));
                    return;
                }
                match disposition {
                    Ok(false) if policy == Some(kouphonic::collections::CollectionError::Stale) => {
                        return;
                    }
                    Ok(true)
                        if policy == Some(kouphonic::collections::CollectionError::Stale)
                            && refreshable == Ok(true) =>
                    {
                        self.selection.borrow_mut().leave();
                        self.counts_invalid.set(true);
                        self.refresh_catalog.set(true);
                        if read == Ok(true) {
                            return;
                        }
                    }
                    Err(protocol) => {
                        self.error(protocol);
                        return;
                    }
                    _ => (),
                }
            }
            Route::Summary(expected) | Route::Point(expected, _)
                if policy == Some(kouphonic::collections::CollectionError::Stale) =>
            {
                if self.table.live.get() == Some(expected) {
                    self.table.leave(view);
                    self.art.borrow_mut().rebind(None);
                    self.scope_spec.borrow_mut().take();
                    self.visible_key.borrow_mut().clear();
                }
                return;
            }
            Route::Count(library, catalog)
                if library != self.library_revision.get()
                    || catalog != self.catalog.borrow().incarnation() =>
            {
                self.count_dirty.set(true);
                if policy == Some(kouphonic::collections::CollectionError::Stale) {
                    return;
                }
            }
            Route::Deletion(local) => {
                let _ = self.deletion.borrow_mut().failed(local, error);
            }
            Route::Action(local) => {
                if let Some(action) = self.action.borrow_mut().as_mut() {
                    // A typed Busy from the original Admit proves that no action
                    // token was issued. The Driver still owes capture cleanup.
                    if policy == Some(kouphonic::collections::CollectionError::Busy)
                        && action.admission_pending(local)
                    {
                        self.interaction_driver_not_admitted(action.ticket(), local);
                    }
                    action.failed(local, error.into());
                }
            }
            Route::Mutation(serial) => {
                if serial >= 0 {
                    view.invoke_playlist_dialog_outcome(serial, false, error.into());
                }
            }
            Route::DetailSummary(id, epoch) => {
                if view.get_section() == 4
                    && self.detail_epoch.get() == epoch
                    && self
                        .detail
                        .borrow()
                        .as_ref()
                        .is_some_and(|d| d.stamp.id == id)
                {
                    TableBinding::retire_before(view);
                    view.set_detail_available(false);
                } else {
                    return;
                }
            }
            Route::StageCapture | Route::StageBuild | Route::StageRetire => {
                self.stage_failed(error)
            }
            _ => (),
        }
        self.route_failed(route, error);
    }
    fn ensure_scope(&self, view: &MainWindow, snapshot: &ApplicationSnapshot) {
        if self.fields.renewal.borrow().is_some() {
            return;
        }
        let section = view.get_section();
        let active = (section == 0 || section == 4 && self.detail.borrow().is_some())
            && (!self.fields.enabled.get() || snapshot.fields.ready());
        if !active {
            if self.table.live.get().is_some() {
                self.table.leave(view);
                self.art.borrow_mut().rebind(None);
                self.scope_spec.borrow_mut().take();
                self.visible_key.borrow_mut().clear();
            }
            return;
        }
        let source = if section == 4 {
            let Some(row) = self.detail.borrow().clone() else {
                return;
            };
            if row.stamp.library_revision != snapshot.database_generation
                || self.detail_refresh.get()
                || self.pending.borrow().iter().any(|p| matches!(p.route, Route::DetailSummary(_, epoch) if epoch == self.detail_epoch.get()))
                || !view.get_detail_available()
            {
                if self.table.live.get().is_some() {
                    TableBinding::retire_before(view);
                    self.table.leave(view);
                    self.art.borrow_mut().rebind(None);
                    self.dense.borrow_mut().clear();
                    self.detail_model.clear_pages();
                    self.visible_key.borrow_mut().clear();
                    self.scope_spec.borrow_mut().take();
                    view.set_detail_available(false);
                }
                return;
            }
            s::Source::Members {
                stamp: row.stamp,
                query: if self.fields.enabled.get() {
                    self.fields.query.borrow().clone()
                } else {
                    query(self.detail_sort.get(), self.detail_desc.get())
                },
                order: self.detail_order.get(),
            }
        } else {
            s::Source::Songs(if self.fields.enabled.get() {
                self.fields.query.borrow().clone()
            } else {
                query(view.get_sort_column(), view.get_sort_descending())
            })
        };
        let detail_revision = match &source {
            s::Source::Members { stamp, .. } => stamp.revision,
            _ => 0,
        };
        let spec = (
            snapshot.query_generation,
            snapshot.database_generation,
            section,
            if section == 4 {
                self.detail_sort.get()
            } else {
                view.get_sort_column()
            },
            if section == 4 {
                self.detail_desc.get()
            } else {
                view.get_sort_descending()
            },
        );
        // A cached source specification is not an affine live scope owner.
        // Once its original retirement is fully acknowledged, read demand may
        // open a new scope instead of stranding a ready Songs visit forever.
        let owner_absent = self.table.live.get().is_none()
            && self.table.presentation_current()
            && !self.table.unsettled()
            && !self.table.has_queued()
            && self.table.actions.borrow().quiescent();
        let same = !owner_absent
            && *self.scope_spec.borrow() == Some(spec)
            && self
                .scope_source
                .borrow()
                .as_ref()
                .is_some_and(|old| match (old, &source) {
                    (
                        s::Source::Members {
                            stamp: a,
                            query: qa,
                            order: oa,
                        },
                        s::Source::Members {
                            stamp: b,
                            query: qb,
                            order: ob,
                        },
                    ) => a == b && qa == qb && oa == ob,
                    (s::Source::Songs(a), s::Source::Songs(b)) => a == b,
                    _ => false,
                });
        if !view.get_main_content_visible() {
            if !same {
                self.table.leave(view);
                self.art.borrow_mut().rebind(None);
                self.scope_spec.borrow_mut().take();
                self.retire_field_rows(view);
                self.fields.display.borrow_mut().clear();
            }
            return;
        }
        if !same && !view.get_sort_pending() {
            let epoch = self.bump();
            TableBinding::retire_before(view);
            self.art.borrow_mut().rebind(None);
            // The replacement scope reply is asynchronous. Retire the old
            // field projection before this turn can publish for its new source.
            if self.fields.enabled.get() {
                self.retire_field_rows(view);
                self.fields.display.borrow_mut().clear();
            }
            self.dense.borrow_mut().clear();
            self.detail_model.clear_pages();
            self.visible_key.borrow_mut().clear();
            self.checked.set(0);
            self.table_total.set(None);
            self.table
                .operation_document(self.take_scope_document(snapshot));
            self.begin_track_content(view, &source, snapshot.database_generation,
                if section == 4 { epoch } else { snapshot.query_generation }, epoch);
            if let Err(error) = self.table.replace_scope(
                view,
                source.clone(),
                if section == 4 {
                    epoch
                } else {
                    snapshot.query_generation
                },
                epoch,
            ) {
                self.fail_track_content(&error);
                self.error(error);
            }
            *self.scope_source.borrow_mut() = Some(source);
            *self.scope_spec.borrow_mut() = Some(spec);
            self.last_selection_revision.set(detail_revision);
            view.set_song_cells(ModelRc::from(self.table.cells.clone()));
            view.set_detail_cells(ModelRc::from(self.table.cells.clone()));
        }
    }
    fn publish_catalog(&self, view: &MainWindow, destination: bool) {
        let pager = if destination {
            &self.destinations
        } else {
            &self.catalog
        };
        let (publication, count_publication, revision) = {
            let pager = pager.borrow();
            (
                pager.publication(),
                pager.count_publication(),
                pager.page().map(|page| page.revision),
            )
        };
        let counts_changed = !destination && self.seen_catalog_counts.get() != count_publication;
        let seen = if destination {
            &self.seen_destination
        } else {
            &self.seen_catalog
        };
        let changed = seen.get() != publication;
        let (checks_changed, needs_scope) = if destination {
            (false, false)
        } else {
            let selection = self.selection.borrow();
            let previous = self.seen_checks.borrow();
            (
                !selection
                    .page_checks()
                    .iter()
                    .map(|r| (r.playlist, r.checked))
                    .eq(previous.iter().copied()),
                revision.is_some_and(|revision| {
                    self.catalog_revision.get() != Some(revision)
                        || (selection.scope().is_none() && !selection.busy())
                }),
            )
        };
        if !changed && !counts_changed && !checks_changed && !needs_scope {
            return;
        }
        // No callback/yield occurs between the borrowed decision and this
        // snapshot. Drop every RefCell borrow before scope work or publication.
        let page = {
            let pager = pager.borrow();
            pager.page().map(|page| {
                catalog_projection_work!(work => {
                    work.page_vectors += 1;
                    work.rows += page.rows.len();
                    work.leases += usize::from(page.lease.is_some());
                });
                (
                    page.revision,
                    page.index,
                    page.rows.clone(),
                    page.lease.clone(),
                    pager.previous_enabled(),
                    pager.next_enabled(),
                )
            })
        };
        let Some((revision, _index, rows, lease, previous, next)) = page else {
            seen.set(publication);
            if !destination {
                self.seen_catalog_counts.set(count_publication);
            }
            if !destination
                && self.retaining_catalog.get()
                && self.catalog.borrow().error().is_none()
            {
                // Old pixels retain their original charge. lookup() sees no
                // current page and the renewed display key rejects held input.
                *self.seen_checks.borrow_mut() = self
                    .selection
                    .borrow()
                    .page_checks()
                    .iter()
                    .map(|r| (r.playlist, r.checked))
                    .collect();
                return;
            }
            TableBinding::retire_before(view);
            catalog_projection_work!(work => { work.publications += 1; });
            if destination {
                // The picker caches its row model by this published revision.
                self.destination_revision.borrow_mut().clear();
                view.set_playlist_destinations(ModelRc::default());
                view.set_destination_previous("".into());
                view.set_destination_next("".into());
            } else {
                // Consume the checkbox observation with this absent-page
                // publication too. After leaving Playlists its page is empty;
                // an old receipt would retire active Songs presses every turn.
                *self.seen_checks.borrow_mut() = self
                    .selection
                    .borrow()
                    .page_checks()
                    .iter()
                    .map(|row| (row.playlist, row.checked))
                    .collect();
                view.set_playlist_rows(ModelRc::default());
                view.set_playlist_navigation(format!("page:{publication}").into());
                view.set_playlist_previous("".into());
                view.set_playlist_next("".into());
            }
            return;
        };
        if !destination && (changed || needs_scope) {
            if self.staging.borrow().is_some()
                || (self.deletion.borrow().busy() && !self.deletion.borrow().transferred())
                || self.action.borrow().is_some()
            {
                return;
            }
            let epoch = self.bump();
            if self.catalog_revision.get() != Some(revision)
                || self.selection.borrow().scope().is_none()
            {
                self.selection
                    .borrow_mut()
                    .replace_scope(revision, epoch, epoch);
                self.catalog_revision.set(Some(revision));
            }
            let ids: Vec<_> = rows
                .iter()
                .filter_map(|r| match r.stamp.id {
                    CollectionId::Playlist(id) => Some(id),
                    _ => None,
                })
                .collect();
            if let Err(error) = self.selection.borrow_mut().set_page(&ids) {
                self.error(error);
            }
        }
        let current: Vec<_> = self
            .selection
            .borrow()
            .page_checks()
            .iter()
            .map(|r| (r.playlist, r.checked))
            .collect();
        catalog_projection_work!(work => {
            work.check_vectors += 1;
            work.check_values += current.len();
        });
        if rows.len() > super::playlist_presentation::MAX_ROWS {
            self.error("Playlist projection exceeds its admitted page limits.");
            return;
        }
        // Page publications invalidate only page gestures. A dialog's context
        // and source capture survive ordinary destination loading and paging.
        let next_revision = if !destination && !changed && !needs_scope {
            self.playlist_revision.borrow().clone()
        } else {
            format!("catalog:{}:{}", revision, self.bump())
        };
        let tokens: Vec<_> = rows
            .iter()
            .map(|r| {
                if destination {
                    format!("{}@{}", key(r.stamp), next_revision)
                } else {
                    key(r.stamp)
                }
            })
            .collect();
        let flags: Vec<_> = rows
            .iter()
            .map(|row| {
                let checked = match row.stamp.id {
                    CollectionId::Playlist(id) => {
                        current.iter().find(|r| r.0 == id).and_then(|r| r.1)
                    }
                    _ => None,
                };
                (checked.unwrap_or(false), destination || checked.is_some())
            })
            .collect();
        let borrowed: Vec<_> = rows
            .iter()
            .zip(&tokens)
            .zip(&flags)
            .map(
                |((r, token), (_, ready))| super::playlist_presentation::Row {
                    token,
                    name: &r.name,
                    count: r.count,
                    ready: *ready,
                },
            )
            .collect();
        if super::playlist_presentation::admit_page(&borrowed, &next_revision).is_err() {
            self.error("Playlist projection exceeds its admitted page limits.");
            return;
        }
        let projected: Vec<PlaylistRow> = borrowed
            .iter()
            .zip(&flags)
            .map(|(r, (checked, _))| PlaylistRow {
                token: r.token.into(),
                name: r.name.into(),
                count: r.count.map_or_else(String::new, |n| n.to_string()).into(),
                checked: *checked,
                ready: r.ready,
            })
            .collect();
        seen.set(publication);
        if !destination {
            self.seen_catalog_counts.set(count_publication);
        }
        if changed || needs_scope {
            TableBinding::retire_before(view);
        }
        if destination {
            *self.destination_revision.borrow_mut() = next_revision.clone();
        } else {
            *self.playlist_revision.borrow_mut() = next_revision.clone();
            view.set_playlist_revision(next_revision.clone().into());
        }
        let current_model = if destination {
            view.get_playlist_destinations()
        } else {
            view.get_playlist_rows()
        };
        let (model, retired) = PlaylistModel::publish(&current_model, projected, lease);
        if !destination {
            self.retaining_catalog.set(false);
            if changed && (retired.is_some() || current_model.row_count() == 0) {
                view.set_playlist_navigation(format!("page:{publication}").into());
            }
        }
        catalog_projection_work!(work => { work.publications += 1; });
        if destination {
            view.set_playlist_destinations(model);
            view.set_destination_previous(
                if previous {
                    format!("previous@{next_revision}")
                } else {
                    String::new()
                }
                .into(),
            );
            view.set_destination_next(
                if next {
                    format!("next@{next_revision}")
                } else {
                    String::new()
                }
                .into(),
            );
        } else {
            view.set_playlist_rows(model);
            view.set_playlist_previous(if previous { "previous" } else { "" }.into());
            view.set_playlist_next(if next { "next" } else { "" }.into());
            *self.seen_checks.borrow_mut() = current;
        }
        let selection = self.selection.borrow();
        let count = selection.checked_count();
        view.set_playlist_checked_count(count.min(i32::MAX as u64) as i32);
        view.set_playlist_capture(if count > 0 && !selection.busy() {
            format!("checked:{}:{}", revision, self.epoch.get()).into()
        } else {
            "".into()
        });
    }
    fn publish_selection_state(&self, view: &MainWindow, snapshot: &ApplicationSnapshot) {
        let normal = snapshot.state == ApplicationState::Ready
            && view.get_main_content_visible()
            && view.get_ready()
            && !self.closing.get()
            && !view.get_closing()
            && !view.get_sort_pending()
            && !view.get_collection_modal();
        let scope = self.table.live.get();
        let current = scope.is_some_and(|scope| {
            scope.library_revision == snapshot.database_generation
                && ((self.fields.enabled.get()
                    && snapshot.fields.ready()
                    && matches!(view.get_section(), 0 | 4))
                    || (view.get_section() == 0
                        && self.songs.stamp.get()
                            == PageStamp {
                                query_generation: snapshot.query_generation,
                                db_generation: snapshot.database_generation,
                            })
                    || (view.get_section() == 4 && view.get_detail_available()))
        });
        let actions = self.table.actions.borrow();
        let pending = actions.all_pending();
        let total = self.table_total.get().or_else(|| {
            if current && self.fields.enabled.get() {
                self.fields.display.borrow().count
            } else if current && view.get_section() == 0 {
                Some(snapshot.count)
            } else if current && view.get_section() == 4 {
                self.dense.borrow().count()
            } else {
                None
            }
        });
        self.table.accept_count(self.checked.get());
        let count = self.table.displayed_count(self.checked.get());
        let intended_all = self.table.intended_all();
        let all = intended_all.unwrap_or_else(|| total.is_some_and(|n| n > 0 && count == n));
        let partial = intended_all.is_none() && total.is_some_and(|n| count > 0 && count < n);
        let ready = normal
            && !view.get_track_table_busy()
            && current
            && total.is_some()
            && self.table.input_ready();
        drop(actions);
        let state = HeaderState {
            checked: count,
            total,
            ready,
            pending,
        };
        if self.table_header.replace(Some(state)) != Some(state) {
            // Mixed/count/known changes are authority changes even when the
            // captured checked bit and ready flag happen to compare equal.
            self.table.invalidate_header(view);
            self.table.publish_all_state(view, all, ready);
        }
        view.set_table_all_checked(all);
        view.set_table_selection_partial(partial);
        view.set_table_selection_ready(ready);
        view.set_table_selection_pending(pending);
        view.set_table_has_checked(
            count > 0 && self.table.summary_current.get() && !pending && !self.table.unsettled(),
        );
        view.set_table_footer(
            format!(
                "{count} checked{}",
                if pending { " — selecting…" } else { "" }
            )
            .into(),
        );

        let selection = self.selection.borrow();
        let total = selection
            .all_progress()
            .and_then(|p| p.total)
            .or(self.playlist_total.get());
        let count = selection.checked_count();
        let current = selection.scope().is_some_and(|scope| {
            Some(scope.catalog_revision) == self.catalog_revision.get()
                && scope.library_revision == snapshot.database_generation
        });
        let ready = normal
            && !view.get_collection_busy()
            && view.get_section() == 1
            && !self.playlist_revision.borrow().is_empty()
            && self.catalog.borrow().page().is_some()
            && current
            && total.is_some()
            && !self.count_dirty.get()
            && !self
                .pending
                .borrow()
                .iter()
                .any(|p| matches!(p.route, Route::Count(..)))
            && selection.input_ready();
        let all = total.is_some_and(|n| n > 0 && count == n);
        let partial = total.is_some_and(|n| count > 0 && count < n);
        let pending = selection.all_pending() || selection.pending();
        let state = HeaderState {
            checked: count,
            total,
            ready,
            pending,
        };
        self.playlist_header.set(Some(state));
        view.set_playlist_checked_count(count.min(i32::MAX as u64) as i32);
        view.set_playlist_page_checked(selection.intended_all().unwrap_or(all));
        view.set_playlist_page_partial(selection.intended_all().is_none() && partial);
        view.set_playlist_selection_ready(ready);
        view.set_playlist_selection_pending(pending);
    }
    fn publish_detail(&self, view: &MainWindow, snapshot: &ApplicationSnapshot) {
        if view.get_section() != 4 {
            return;
        }
        let revision = self.dense.borrow().revision();
        if self.seen_dense.get() != revision {
            TableBinding::retire_before(view);
            let (count, pages) = {
                let dense = self.dense.borrow();
                (
                    dense.count().unwrap_or(0),
                    dense
                        .pages()
                        .iter()
                        .filter(|p| Some(p.stamp) == self.table.live.get())
                        .map(|p| p.page.clone())
                        .collect::<Vec<_>>(),
                )
            };
            let stamp = self
                .table
                .live
                .get()
                .map(|s| PageStamp {
                    query_generation: s.token.query_epoch(),
                    db_generation: s.library_revision,
                })
                .unwrap_or_default();
            let offsets =
                super::viewport_offsets(view.get_detail_scroll_y(), view.get_detail_row_height());
            if let Err(error) = self.detail_model.update(count, stamp, &pages, offsets) {
                self.error(error);
            }
            self.seen_dense.set(revision);
        }
        let playing = self.detail_model.index(snapshot.playing);
        if view.get_detail_playing() != playing {
            TableBinding::retire_before(view);
            view.set_detail_playing(playing);
        }
    }
    fn visible(&self, view: &MainWindow) {
        if !view.get_track_viewport_active() {
            return;
        }
        let Some(scope) = self.table.live.get() else {
            return;
        };
        let detail = view.get_section() == 4;
        let (model, first, count) = if detail {
            (
                &self.detail_model,
                view.get_detail_first_row(),
                view.get_detail_visible_count().max(0) as usize,
            )
        } else {
            let height = view.get_song_row_height().max(1.0);
            (
                &self.songs,
                ((-view.get_song_scroll_y()).max(0.0) / height).floor() as i32,
                ((view.get_song_visible_height() / height).ceil() as usize + 2).min(128),
            )
        };
        let identities = model.visible_identities(first, count.min(128));
        let key: Vec<_> = identities
            .iter()
            .map(|(index, id, _)| (*index as usize, *id))
            .collect();
        let physical = (if detail {
            view.get_detail_row_height()
        } else {
            view.get_song_row_height()
        } * view.window().scale_factor())
        .ceil()
        .max(1.0) as u32;
        if *self.visible_key.borrow() == key {
            if self.artwork_edge.get() != physical {
                TableBinding::retire_before(view);
                if let Err(error) = self.art.borrow_mut().demand(view, &self.table, physical) {
                    self.error(error);
                } else {
                    self.artwork_edge.set(physical);
                }
            }
            return;
        }
        let old = self.table.visible.borrow().clone();
        let known_zero = self.checked.get() == 0
            && self.table.summary_current.get()
            && !self.summary_dirty.get()
            && !self.table.actions.borrow().pending()
            && !self
                .pending
                .borrow()
                .iter()
                .any(|p| matches!(p.route, Route::Summary(_) | Route::Table(_, _)));

        let rows: Vec<_> = key
            .iter()
            .map(|(index, track)| {
                // Rich pages are immutable and their checkbox sidecars predate
                // subsequent SQL clicks/ranges. Only retain current visible
                // Point/Click acknowledgments; cold rows are inspected in SQL.
                let checked = {
                    old.iter()
                        .find(|r| r.track == *track)
                        .and_then(|r| r.checked)
                        .or_else(|| known_zero.then_some(false))
                };
                Visible {
                    index: *index,
                    track: *track,
                    checked,
                }
            })
            .collect();
        if let Err(error) = self.table.publish_visible(view, model.row_count(), &rows) {
            self.error(error);
            return;
        }
        *self.visible_key.borrow_mut() = key;
        if scope == self.table.live.get().unwrap() {
            if let Err(error) = self.art.borrow_mut().demand(view, &self.table, physical) {
                self.error(error);
            } else {
                self.artwork_edge.set(physical);
            }
        }
    }
    fn schedule(&self) {
        let track_viewport_active = self
            .view
            .upgrade()
            .is_some_and(|view| view.get_track_viewport_active());
        if self.free(Client::Groups)
            && let Some((local, request, entry_proof)) = self.groups.borrow_mut().next_proved()
        {
            let proof = match request {
                g::Request::OpenScope { .. }
                | g::Request::Click { .. }
                | g::Request::BeginAll { .. } => entry_proof,
                g::Request::OpenCapture { .. } => self
                    .interaction_ui
                    .document
                    .get()
                    .or(self.fields.group_operation_proof.get()),
                _ => self.fields.group_operation_proof.get(),
            };
            self.enqueue_proved(
                Client::Groups,
                Route::Groups(local),
                w::Request::GroupsSelection(request),
                proof,
            );
        }
        if self.free(Client::Actions) {
            let deletion_step = self.deletion.borrow_mut().next();
            if let Some((local, step)) = deletion_step {
                match step {
                    DeleteStep::Request(request) => {
                        self.enqueue(Client::Actions, Route::Deletion(local), *request);
                    }
                    DeleteStep::Control(control) => {
                        if self.control.borrow().is_none() {
                            let serial = self
                                .control_serial
                                .get()
                                .checked_add(1)
                                .expect("receipt request identity exhausted");
                            self.control_serial.set(serial);
                            *self.control.borrow_mut() = Some(ControlPending {
                                local: serial,
                                original: local,
                                control: Some(control),
                            });
                        } else {
                            let _ = self.deletion.borrow_mut().not_admitted(local);
                        }
                    }
                }
            } else if let Some((ticket, local, request, document)) = {
                let mut slot = self.action.borrow_mut();
                slot.as_mut()
                    .filter(|action| {
                        matches!(
                            action.service_readiness(&self.app),
                            ServiceReadiness::Runnable
                        )
                    })
                    .and_then(|action| {
                        action
                            .next(&self.app)
                            .map(|(local, request)| {
                                (action.ticket(), local, request, action.track_capture_document())
                            })
                    })
            } {
                self.interaction_driver_request_started(ticket, local, &request);
                if !self.enqueue_proved(Client::Actions, Route::Action(local), request, document) {
                    self.not_admitted(Route::Action(local));
                }
            } else if let Some(stage) = self
                .staging
                .borrow()
                .as_ref()
                .filter(|s| !s.halted && !s.recovery.sql_unavailable())
            {
                let request = if stage.retiring {
                    stage.capture.map(|capture| {
                        (
                            Route::StageRetire,
                            w::Request::PlaylistsSelection(p::Request::RetireCapture(capture)),
                        )
                    })
                } else if let Some(capture) = stage.capture {
                    (!stage.ready).then_some((
                        Route::StageBuild,
                        w::Request::PlaylistsSelection(p::Request::BuildCapture(capture)),
                    ))
                } else {
                    Some((
                        Route::StageCapture,
                        w::Request::PlaylistsSelection(p::Request::OpenCapture {
                            token: stage.scope,
                            kind: stage.kind,
                        }),
                    ))
                };
                if let Some((route, request)) = request {
                    self.enqueue(Client::Actions, route, request);
                }
            }
        }
        if self.free(Client::Table)
            && (!self.closing.get() || self.action.borrow().is_none())
            && let Some((local, request, proof)) = self.table.next_proved()
        {
            let changed = match request {
                s::Request::Click {
                    track,
                    checked,
                    shift: false,
                    ..
                } => Some((track, checked)),
                _ => None,
            };
            self.enqueue_proved(
                Client::Table,
                Route::Table(local, changed),
                w::Request::Selection(request),
                proof,
            );
        }
        // Deletion may still receive or retire a capture backed by this scope
        // after navigation. Let its original cleanup finish before changing it.
        if self.deletion.borrow().startup_ready()
            && self.deletion.borrow().close_ready()
            && self.free(Client::Playlists)
            && let Some((local, request)) = self.selection.borrow_mut().next()
        {
            self.enqueue(Client::Playlists, Route::Selection(local), request);
        }
        if self.closing.get() {
            return;
        }
        if self.free(Client::QueueDisplay)
            && let Some((local, request)) = self.queue_display.next()
        {
            self.catalog.borrow_mut().evict_suspended_projection();
            self.enqueue(Client::QueueDisplay, Route::QueueDisplay(local), request);
        }
        // Bulk/range continuations own progression. Per-row decorations must
        // not repeatedly take the next SQL opportunity while they are pending.
        if self.free(Client::Display) && !self.table.actions.borrow().pending() {
            if self
                .table
                .live
                .get()
                .is_some_and(|scope| scope.collection.is_some())
            {
                self.prepare_song_hydration();
            }
            if self.summary_dirty.get() {
                if let Some(scope) = self.table.live.get() {
                    self.summary_dirty.set(false);
                    self.enqueue(
                        Client::Display,
                        Route::Summary(scope),
                        w::Request::Selection(s::Request::Summary(scope.token)),
                    );
                }
            } else if track_viewport_active
                && let Some((scope, track)) = self.table.live.get().and_then(|scope| {
                    self.table
                        .visible
                        .borrow()
                        .iter()
                        .find(|r| r.checked.is_none())
                        .map(|r| (scope, r.track))
                })
            {
                self.enqueue(
                    Client::Display,
                    Route::Point(scope, track),
                    w::Request::Selection(s::Request::InspectPoint {
                        token: scope.token,
                        track,
                    }),
                );
            } else if self.fields.enabled.get() && self.fields.renewal.borrow().is_none() {
                if track_viewport_active
                    && let Some((local, request)) = self.fields.display.borrow_mut().next()
                {
                    self.enqueue(Client::Display, Route::FieldDisplay(local), request);
                }
            } else if track_viewport_active
                && let Some((local, request)) = self.dense.borrow_mut().next()
            {
                self.enqueue(Client::Display, Route::Dense(local), request);
            }
        }
        if self.free(Client::Catalog) {
            if self.catalog.borrow().busy() || self.destinations.borrow().busy() {
                self.prepare_song_hydration();
            }
            if self.detail_refresh.replace(false) {
                if let Some(detail) = self.detail.borrow().clone() {
                    self.enqueue(
                        Client::Catalog,
                        Route::DetailSummary(detail.stamp.id, self.detail_epoch.get()),
                        w::Request::Summary(detail.stamp.id),
                    );
                }
            } else if self
                .view
                .upgrade()
                .is_some_and(|view| view.get_main_content_visible())
                && self.fields.catalog_wanted.replace(false)
            {
                if let Some(stamp) = self.fields.catalog.get() {
                    self.enqueue_proved(
                        Client::Catalog,
                        Route::FieldCatalog(stamp),
                        w::Request::FieldGroups {
                            field: stamp.field,
                            registry: stamp.registry,
                            after: self.fields.catalog_after.get(),
                        },
                        self.fields.catalog_proof.get(),
                    );
                }
            } else if self.count_dirty.replace(false) {
                self.enqueue(
                    Client::Catalog,
                    Route::Count(
                        self.library_revision.get(),
                        self.catalog.borrow().incarnation(),
                    ),
                    w::Request::PlaylistCount,
                );
            } else if let Some((local, request)) = self.destinations.borrow_mut().next() {
                self.enqueue(Client::Catalog, Route::Catalog(local, true), request);
            } else if let Some((local, request)) = self.catalog.borrow_mut().next() {
                self.enqueue(Client::Catalog, Route::Catalog(local, false), request);
            } else if self
                .view
                .upgrade()
                .is_some_and(|view| view.get_section() == 1 && view.get_main_content_visible())
            {
                let scan = self.member_count_scan.get().filter(|token| {
                    self.catalog
                        .borrow()
                        .page()
                        .is_some_and(|p| p.rows.iter().any(|r| r.stamp == token.stamp()))
                });
                let stamp = scan.map(w::ScanToken::stamp).or_else(|| {
                    self.catalog.borrow().page().and_then(|p| {
                        p.rows
                            .iter()
                            .find(|r| {
                                r.count.is_none()
                                    && !self.member_count_failed.borrow().contains(&r.stamp)
                            })
                            .map(|r| r.stamp)
                    })
                });
                if let Some(stamp) = stamp {
                    let request = scan.map_or(w::Request::BeginCount(stamp), w::Request::Scan);
                    self.enqueue(
                        Client::Catalog,
                        Route::MemberCount(stamp, self.catalog.borrow().incarnation()),
                        request,
                    );
                }
            }
        }
    }
    fn invalidate_action_effect(&self, view: &MainWindow, effect: ActionEffect) {
        let changed = effect.changed_collection();
        let unknown = matches!(
            effect.publication,
            PublicationEffect::ReadbackRequired | PublicationEffect::Pending
        );
        let playlist = matches!(effect.target, EffectTarget::NewPlaylist)
            || changed.is_some_and(|id| matches!(id, CollectionId::Playlist(_)));
        if !matches!(effect.publication, PublicationEffect::NotPublished) {
            self.selection.borrow_mut().leave();
            self.catalog_revision.set(None);
            if playlist || unknown || view.get_section() == 1 || self.dialog.borrow().is_some() {
                self.counts_invalid.set(true);
                self.refresh_catalog.set(true);
            }
            if unknown
                || self
                    .detail
                    .borrow()
                    .as_ref()
                    .is_some_and(|d| Some(d.stamp.id) == changed)
            {
                self.detail_refresh.set(true);
                view.set_detail_available(false);
            }
        }
    }
    fn retain_failed_queue_feedback(
        &self,
        view: &MainWindow,
        ack: kouphonic::application::QueueAcknowledgment,
        before: Option<slint::SharedString>,
    ) {
        if let Some(before) = before {
            let after = view.get_error_message();
            if after != before {
                *self.queue_error_feedback.borrow_mut() = Some((ack, after));
            }
        }
    }
    fn restore_queue_owner_error(&self, view: &MainWindow, snapshot: &ApplicationSnapshot) {
        let pending = self.queue_error_feedback.borrow_mut().take();
        let Some((ack, feedback)) = pending else {
            return;
        };
        if view.get_error_message() != feedback {
            return; // A newer owner/frontend message already owns the property.
        }
        if snapshot.queues.acknowledgment == Some(ack) {
            if let Some(error) = snapshot.error.as_ref() {
                super::notification_root::transport(
                    view,
                    snapshot.database_generation,
                    Some(error),
                );
            }
        } else if snapshot
            .queues
            .acknowledgment
            .is_none_or(|old| old.ticket.0 < ack.ticket.0)
        {
            // Stream delivery may precede its published snapshot. Retain only
            // this actual feedback ownership until its matching owner arrives.
            *self.queue_error_feedback.borrow_mut() = Some((ack, feedback));
        }
    }
    fn refresh_catalogs(&self, view: &MainWindow) {
        if self.closing.get() {
            self.refresh_catalog.set(false);
            return;
        }
        // The original capture/deletion/action owns its scope until terminal
        // readback and retirement. A read refresh cannot retire it underneath.
        if self.detail_delete.borrow().is_some()
            || self.staging.borrow().is_some()
            || self.action.borrow().is_some()
            || (self.deletion.borrow().busy() && !self.deletion.borrow().transferred())
        {
            return;
        }
        if !self.refresh_catalog.replace(false) {
            return;
        }
        TableBinding::retire_before(view);
        let retain = view.get_section() == 1 && view.get_playlist_rows().row_count() > 0;
        let counts_invalid = self.counts_invalid.replace(false);
        if retain && counts_invalid {
            let rows = view.get_playlist_rows();
            if let Some(model) = rows.as_any().downcast_ref::<PlaylistModel>() {
                for index in 0..rows.row_count() {
                    model.update(index, |row| row.count = "".into());
                }
            }
        }
        self.retaining_catalog.set(retain);
        self.member_count_scan.set(None);
        self.member_count_failed.borrow_mut().clear();
        // Refresh the data receipt without dropping a compatible visible model.
        // Its action key is revoked synchronously, before any old completion.
        let pending_key = format!("catalog-pending:{}", self.bump());
        *self.playlist_revision.borrow_mut() = pending_key.clone();
        view.set_playlist_revision(pending_key.into());
        view.set_playlist_selection_ready(false);
        view.set_playlist_capture("".into());
        self.catalog.borrow_mut().reset(None);
        self.selection.borrow_mut().leave();
        self.catalog_revision.set(None);
        if matches!(self.dialog.borrow().as_ref(), Some(Dialog::Destination(_))) {
            self.destinations.borrow_mut().reset(None);
        } else {
            self.destinations.borrow_mut().clear();
        }
        self.count_dirty.set(true);
        if !retain || counts_invalid {
            self.playlist_total.set(None);
            view.set_playlist_total(-1);
        }
        if view.get_section() != 1 {
            self.catalog.borrow_mut().suspend_projection();
        }
    }
    pub fn set_window_active(&self, view: &MainWindow, active: bool) {
        self.art.borrow_mut().set_window_active(view, &self.table, active);
        if self.queue_display.set_window_active(active) {
            self.service_queue_follow();
        }
    }
    pub fn present(&self, view: &MainWindow, snapshot: &ApplicationSnapshot) {
        if self.presenting.replace(true) {
            return;
        }
        let _turn = PresentationTurn(&self.presenting);
        if !self.continuation_servicing.get()
            && !self.continuation_scheduled.get()
            && let Some(wake) = self.continuation.borrow().as_ref()
        {
            // Fallback may consume work while a successful event is delayed.
            // Only that event's affine delivery receipt can release its slot.
            let _ = wake.take_pending();
        }
        // A pre-Owner initialization failure has no runtime library_failure
        // field. Actual Application completion still proves its SQL service
        // cannot accept more work; accepted replies/grants remain owned below.
        let sql_finished = self.app.is_finished()
            && matches!(snapshot.state, ApplicationState::Closed | ApplicationState::Error);
        if (snapshot.library_failure.is_some() || sql_finished) && !self.fatal_sql.replace(true) {
            TableBinding::retire_before(view);
            self.terminal_wakeup(TerminalWake::SqlUnavailable);
        }
        self.observe_fields(view, snapshot);
        self.observe_group_checks(view, snapshot);
        let library_changed = self.library_revision.replace(snapshot.database_generation)
            != snapshot.database_generation;
        if library_changed && !self.closing.get() {
            self.retaining_catalog.set(false);
            view.set_playlist_rows(ModelRc::default());
            TableBinding::retire_before(view);
            view.invoke_retire_collection_overlays();
            self.table.leave(view);
            self.art.borrow_mut().rebind(None);
            self.dense.borrow_mut().clear();
            self.detail_model.clear_pages();
            self.visible_key.borrow_mut().clear();
            self.scope_spec.borrow_mut().take();
            self.counts_invalid.set(true);
            self.refresh_catalog.set(true);
            if self.detail.borrow().is_some() {
                self.detail_epoch.set(self.bump());
                self.detail_refresh.set(true);
                view.set_detail_available(false);
            }
        }
        let queue_key: Vec<_> = snapshot.queues.rows.iter().map(|row| row.stamp).collect();
        let catalog_changed = self
            .last_catalog_revision
            .replace(snapshot.queues.catalog_revision)
            != snapshot.queues.catalog_revision;
        if !self.closing.get() && (catalog_changed || *self.last_queue.borrow() != queue_key) {
            *self.last_queue.borrow_mut() = queue_key;
            // Playing/MRU changes also advance the shared SQL catalog currency.
            // Remember hidden changes before any old frontend reply is consumed.
            self.counts_invalid.set(true);
            self.refresh_catalog.set(true);
        }
        self.refresh_catalogs(view);
        // Invalidate before consuming any old reply, including a rank for a
        // formerly consumed current track under an otherwise identical SQL stamp.
        let stamp = (!self.closing.get() && snapshot.state == ApplicationState::Ready)
            .then(|| snapshot.queues.rows.iter().find(|r| matches!(r.stamp.id, CollectionId::Queue(id) if Some(id) == snapshot.queues.selected)).map(|r| r.stamp)).flatten()
            .filter(|s| s.library_revision == snapshot.database_generation);
        self.queue_display
            .bind_observation(stamp, snapshot.queues.display_current(), snapshot.queues.current);
        // This projection is driven by the root's one content-view predicate,
        // shared with Information demand. Main-card navigation keeps this
        // original support owner live; Settings/close still suspends it.
        if view.get_metadata_card_visible() && !self.closing.get() {
            self.queue_display
                .resume_observation(stamp, snapshot.queues.display_current(), snapshot.queues.current);
            self.queue_display.viewport(super::viewport_offsets(
                view.get_queue_scroll_y(),
                view.get_queue_row_height(),
            ));
        } else {
            self.queue_display.suspend_projection();
        }
        for _ in 0..32 {
            let Some(ack) = self.app.take_queue_acknowledgment() else {
                break;
            };
            let before = (ack.outcome == QueueOutcome::Failed).then(|| view.get_error_message());
            self.queue.accept_ack(view, ack);
            self.retain_failed_queue_feedback(view, ack, before);
            let keyboard_returned = self
                .keyboard_retirement
                .borrow()
                .as_ref()
                .is_some_and(|owner| owner.command.is_none() && owner.ticket == ack.ticket);
            if keyboard_returned {
                self.keyboard_retirement.borrow_mut().take();
                self.owner_released(ReleaseOwner::Keyboard);
            }
            if let Some(action) = self.action.borrow_mut().as_mut() {
                action.acknowledge(ack);
            }
        }
        let lost = self.app.queue_acknowledgments_lost();
        if lost != self.last_lost.replace(lost) {
            self.error("A queue acknowledgment could not be delivered. Its outcome remains unresolved; do not replay it.");
        }
        let deferred_catalog = self.catalog_completion.borrow_mut().take();
        if let Some(completion) = deferred_catalog {
            self.completion_snapshot(view, completion, Some(snapshot));
        }
        for _ in 0..8 {
            let Some(completion) = self.app.take_collection_completion() else {
                break;
            };
            self.completion_snapshot(view, completion, Some(snapshot));
        }
        // Matching refusal/error with no capture and no accepted stage request
        // proves that this frontend record owns no SQL token. Ordinary UI must
        // recover too; an unknown accepted outcome still stays pending here.
        let empty_stage = self
            .staging
            .borrow()
            .as_ref()
            .is_some_and(|s| s.retiring && s.capture.is_none() && !s.unresolved_capture)
            && !self.pending.borrow().iter().any(|p| {
                matches!(
                    p.route,
                    Route::StageCapture | Route::StageBuild | Route::StageRetire
                )
            });
        if empty_stage {
            self.staging.borrow_mut().take();
            self.source.borrow_mut().take();
        }
        if self.fatal_sql.get() {
            self.advance_sql_free_action();
        }
        let transferred = self
            .action
            .borrow_mut()
            .as_mut()
            .and_then(|action| action.transferred_menu.take());
        if let Some(serial) = transferred {
            self.action_transferred.set(true);
            let _ = self.table.actions.borrow_mut().action_admitted(serial);
        }
        self.retire_stale_preparing_row_play();
        self.interaction_ready_sources();
        let row_play = self.interaction.borrow().row_play_session().is_some()
            || self.action.borrow().as_ref().is_some_and(Driver::is_keyboard_row_play);
        self.advance_interaction(view, snapshot);
        self.observe_interaction_terminal_receipt();
        let completed = self
            .action
            .borrow()
            .as_ref()
            .filter(|a| a.done() && self.interaction_driver_releasable(a.ticket()))
            .map(|a| (a.ticket(), a.result, a.error.clone(), a.action_effect()));
        if let Some((ticket, result, error, effect)) = completed {
            if self.action.borrow().as_ref().is_some_and(|a| a.is_groups()) {
                self.groups.borrow_mut().action_retired();
            }
            self.action.borrow_mut().take();
            self.owner_released(ReleaseOwner::Action);
            // Only the original completed/retired acknowledgment renews cleanup.
            // SQL loss and unresolved failures retain their existing disposition.
            if matches!(
                result,
                Some(QueueOutcome::Completed | QueueOutcome::Superseded)
            ) && !self.fatal_sql.get()
            {
                self.table.actions.borrow_mut().action_retired();
                self.selection.borrow_mut().action_retired();
                self.interaction_ui.row_play_cleanup.set(row_play);
            }
            let error = error.or_else(|| (result == Some(QueueOutcome::Failed)).then(|| {
                snapshot.queues.persistence_error.as_deref().unwrap_or(
                    "The prepared action failed. Its recovery record is preserved; no publication is replayed."
                ).to_owned()
            }));
            let accepted = result == Some(QueueOutcome::Completed);
            if let Some(serial) = self.action_dialog.take() {
                if !accepted && self.action_transferred.get() {
                    view.invoke_dismiss_playlist_dialog();
                } else {
                    view.invoke_playlist_dialog_outcome(
                        serial,
                        accepted,
                        error.clone().unwrap_or_default().into(),
                    );
                }
                self.dialog.borrow_mut().take();
            }
            if self.action_queue_create.replace(false) {
                view.invoke_queue_create_result(accepted);
                view.invoke_retire_queue_popup();
            }
            if let Some(error) = error {
                self.error(error);
            }
            self.source.borrow_mut().take();
            view.set_queue_source_capture("".into());
            self.invalidate_action_effect(view, effect);
            self.interaction_driver_retired(ticket);
        }
        self.acknowledge_interaction_terminal_receipt();
        let action_error = self.action.borrow().as_ref().and_then(|a| a.error.clone());
        self.observe_error(ErrorOwner::Action, action_error);
        self.advance_detail_delete(view);
        if self.deletion.borrow().capture_ready()
            && !self.delete_opened.get()
            && !self.closing.get()
        {
            self.delete_opened.set(true);
            self.open_dialog(Dialog::Delete(format!("delete:{}", self.bump())));
        }
        let outcome = self.deletion.borrow().terminal_outcome();
        if let Some(outcome) = outcome.filter(|_| !self.delete_reported.get()) {
            self.delete_reported.set(true);
            let unprocessed = outcome
                .total
                .saturating_sub(outcome.deleted + outcome.skipped);
            let message = format!(
                "Deleted {}, skipped {}, unprocessed {} playlist(s).",
                outcome.deleted, outcome.skipped, unprocessed
            );
            if let Some(serial) = self.delete_dialog_serial.take() {
                view.invoke_playlist_dialog_outcome(serial, true, message.clone().into());
                self.dialog.borrow_mut().take();
            }
            view.set_playlist_notice(message.into());
            let deleted_detail = self.delete_detail.take();
            if outcome.deleted > 0
                && deleted_detail.is_some_and(|captured| {
                    self.detail
                        .borrow()
                        .as_ref()
                        .is_some_and(|row| row.stamp.id == captured.stamp.id)
                })
                && view.get_section() == 4
            {
                TableBinding::retire_before(view);
                view.invoke_navigate(1);
                self.detail.borrow_mut().take();
                self.catalog.borrow_mut().resume_current();
            }
            self.counts_invalid.set(true);
            self.refresh_catalog.set(true);
            self.detail_refresh.set(true);
        }
        if self.closing.get() {
            self.terminal_wakeup(TerminalWake::Closing);
            super::notification_root::thumbnail_fill(view, None);
            let blocked = self.close_blocked();
            view.set_collection_recovery_notice(blocked.clone().unwrap_or_default().into());
            view.set_collection_recovery_available(self.recovery_available());
            if self.fatal_sql.get() {
                // Actual library terminal evidence means no SQL owner can still
                // service these tokens. Preserve receipts; discard only requests
                // never submitted to Application, then drain accepted completions.
                let unsent = {
                    let mut pending = self.pending.borrow_mut();
                    let mut unsent = Vec::new();
                    let mut i = 0;
                    while i < pending.len() {
                        if pending[i].request.is_some() {
                            unsent.push(pending.remove(i));
                        } else {
                            i += 1;
                        }
                    }
                    unsent
                };
                for pending in unsent {
                    self.not_admitted(pending.route);
                }
                self.advance_sql_free_action();
                self.retire_unsent_control();
                self.advance_keyboard_retirement();
                self.poll_artwork_join();
                return;
            }
            self.deletion.borrow_mut().cancel();
            if self.action.borrow().is_none() && !self.table.actions.borrow().quiescent() {
                self.table.leave(view);
            }
            if let Some(stage) = self.staging.borrow_mut().as_mut() {
                stage.retiring = true;
            }
            let empty_stage = self.staging.borrow().as_ref().is_some_and(|stage| {
                stage.retiring && stage.capture.is_none() && !stage.unresolved_capture
            }) && !self.pending.borrow().iter().any(|pending| {
                matches!(
                    pending.route,
                    Route::StageCapture | Route::StageBuild | Route::StageRetire
                )
            });
            if empty_stage {
                self.staging.borrow_mut().take();
                self.source.borrow_mut().take();
            }
            let may_retire =
                self.deletion.borrow().transferred() || self.deletion.borrow().close_ready();
            if may_retire && self.staging.borrow().is_none() {
                self.selection.borrow_mut().leave();
            }
            self.schedule();
            self.dispatch();
            self.advance_keyboard_retirement();
            self.poll_artwork_join();
            return;
        }
        view.set_collection_recovery_notice(
            self.close_blocked()
                .or_else(|| self.queue.preference_recovery_notice().map(str::to_owned))
                .unwrap_or_default()
                .into(),
        );
        view.set_collection_recovery_available(self.recovery_available());
        let reclaiming =
            self.table.actions.borrow().reclaiming() || self.selection.borrow().reclaiming();
        if !reclaiming {
            self.interaction_ui.row_play_cleanup.set(false);
        }
        let hard_busy = self.close_blocked().is_some()
            || self.staging.borrow().is_some()
            || self.detail_delete.borrow().is_some()
            || (self.deletion.borrow().startup_ready() && self.deletion.borrow().busy());
        let action_busy = self.action.borrow().is_some();
        view.set_collection_busy(
            hard_busy || reclaiming || action_busy || self.keyboard_retirement.borrow().is_some(),
        );
        // Temporary row play keeps its queue reservation while the table keeps
        // accepting input under its own scope and selection authority.
        view.set_track_table_busy(
            hard_busy
                || reclaiming && !row_play && !self.interaction_ui.row_play_cleanup.get()
                || action_busy && !row_play,
        );
        self.art.borrow_mut().current(view, &self.table, snapshot);
        if self.fatal_sql.get() {
            super::notification_root::thumbnail_fill(view, None);
            self.retire_unsent_sql();
            self.advance_sql_free_action();
            self.advance_keyboard_retirement();
            return;
        }
        let failed = snapshot
            .queues
            .acknowledgment
            .filter(|ack| ack.outcome == QueueOutcome::Failed);
        let before = failed
            .filter(|_| snapshot.queues.persistence_error.is_none())
            .map(|_| view.get_error_message());
        self.queue.present(view, snapshot);
        if let Some(ack) = failed {
            self.retain_failed_queue_feedback(view, ack, before);
        }
        self.restore_queue_owner_error(view, snapshot);
        if snapshot.state != ApplicationState::Ready {
            return;
        }
        if !self.art_started.get()
            && let Some(client) = self.app.artwork_authority()
        {
            let attached=if let Some(core)=self.app.take_prepared_artwork() {
                self.art.borrow_mut().attach_prepared(client,snapshot.presentation.thumbnails,core)
            }else{self.art.borrow_mut().attach_cached(client,snapshot.presentation.thumbnails)};
            match attached {
                Ok(()) => {
                    self.art_started.set(true);
                    if let Some(wake) = self.continuation.borrow().as_ref() {
                        self.art.borrow().set_ready_wake(wake.signal_callback());
                    }
                    self.observe_error(ErrorOwner::Artwork, None);
                }
                Err(error) => self.observe_error(
                    ErrorOwner::Artwork,
                    Some(format!("Artwork worker could not start: {error}")),
                ),
            }
        }
        self.refresh_catalogs(view);
        self.art.borrow_mut().cache_controls(view,&self.table);
        let section = view.get_section();
        if self.section.replace(section) != section {
            TableBinding::retire_before(view);
            if section != 1 {
                // Back already refetches under current currency. Retain its
                // scalar cursor, rather than a hidden charged page of names.
                self.catalog.borrow_mut().suspend_projection();
                let _ = self.selection.borrow_mut().set_page(&[]);
                view.set_playlist_rows(ModelRc::default());
            } else if section == 1 {
                // A changed read receipt retires the cursor and restarts at
                // the head; equal currency preserves the exact prior page.
                self.catalog.borrow_mut().resume_current();
            }
            if section != 4 {
                self.dense.borrow_mut().clear();
                self.detail_model.clear_pages();
            }
            if section != 0 && section != 4 {
                self.table.leave(view);
                self.art.borrow_mut().rebind(None);
                self.scope_spec.borrow_mut().take();
            }
        }
        self.ensure_scope(view, snapshot);
        if section == 4 && view.get_track_viewport_active() {
            self.dense.borrow_mut().viewport(super::viewport_offsets(
                view.get_detail_scroll_y(),
                view.get_detail_row_height(),
            ));
        }
        if self.fields.enabled.get() {
            self.publish_fields(view, snapshot);
        } else {
            self.publish_detail(view, snapshot);
            self.visible(view);
        }
        self.publish_track_content(view, snapshot);
        self.advance_keyboard(view);
        self.advance_keyboard_retirement();
        self.publish_catalog(view, false);
        self.publish_catalog(view, true);
        self.publish_selection_state(view, snapshot);
        self.publish_header(view, snapshot);
        #[cfg(feature = "row-input-diagnostics")]
        nt::readiness(self.table.selection_ready() && self.table.visible.borrow().iter().any(|r|r.checked.is_some()),
            view.get_table_selection_ready() && !view.get_table_header_authority().is_empty());
        self.publish_interaction_ui(view);
        self.advance_row_play(view);
        self.queue_follow_visibility(view.get_queue_follow_visible());
        self.service_queue_follow();
        view.set_queue_has_current(self.queue_display.has_current());
        if let Some(labels) = self.queue_display.take_number_labels() {
            view.set_queue_number_sample(
                labels
                    .iter()
                    .map(|s| s.as_str())
                    .collect::<Vec<_>>()
                    .join("\n")
                    .into(),
            );
        }
        view.set_queue_loading(self.queue_display.busy());
        self.observe_error(ErrorOwner::Queue, self.queue_display.error());
        let ready = self.deletion.borrow().startup_ready()
            && !self.table.actions.borrow().reclaiming()
            && self.selection.borrow().presentation_available()
            && !self.deletion.borrow().busy()
            && self.action.borrow().is_none()
            && self.staging.borrow().is_none();
        view.set_collections_available(
            ready && (section != 1 || self.catalog.borrow().page().is_some()),
        );
        view.set_collection_motion(
            !view.get_closing()
                && view.get_motion_speed_index() != 3
                && kouphonic::window::animations_enabled(),
        );
        let driver_errors = [
            (
                ErrorOwner::Dense,
                self.dense.borrow().error().map(str::to_owned),
            ),
            (
                ErrorOwner::Catalog,
                self.catalog.borrow().error().map(str::to_owned),
            ),
            (
                ErrorOwner::Destinations,
                self.destinations.borrow().error().map(str::to_owned),
            ),
            (
                ErrorOwner::Selection,
                self.selection.borrow().error().map(str::to_owned),
            ),
        ];
        for (owner, error) in driver_errors {
            self.observe_error(owner, error);
        }
        self.art.borrow_mut().tick(view, &self.table);
        self.advance_checked_groups(view);
        if let Some((capture, true, false, action)) = self.staging.borrow().as_ref().and_then(|s| {
            s.capture
                .map(|capture| (capture, s.ready, s.retiring, s.action))
        }) && self.source.borrow().is_none()
            && !self.interaction_busy()
        {
            *self.source.borrow_mut() = Some(Source::Playlists { capture });
            if action == PlaylistAction::AddPlaylist {
                self.destinations.borrow_mut().reset(None);
                self.open_dialog(Dialog::CapturedDestination(self.bump()));
            } else {
                view.set_queue_source_capture(format!("playlist-capture:{}", self.bump()).into());
                view.set_queue_anchor_x(24.0);
                view.set_queue_anchor_y(80.0);
                view.invoke_open_queue_popup(true);
            }
        }
        let delete_error = self.deletion.borrow().error().map(str::to_owned);
        let deletion_failed = delete_error.is_some();
        self.observe_error(ErrorOwner::Deletion, delete_error);
        if deletion_failed
            && self.delete_opened.get()
            && self.deletion.borrow().close_ready()
            && self.deletion.borrow().terminal_outcome().is_none()
        {
            self.dialog.borrow_mut().take();
            view.invoke_dismiss_playlist_dialog();
            self.delete_opened.set(false);
        }
        self.schedule();
        self.dispatch();
    }
    pub fn begin_close(&self, view: &MainWindow) {
        self.discard_row_play();
        self.detail_delete.borrow_mut().take();
        self.retire_queue_follow();
        self.begin_interaction_close();
        #[cfg(feature = "row-input-diagnostics")]
        if !self.closing.get() {
            if let Some(trace) = &self.table.diagnostics {
                super::row_input_diagnostics::sample(&self.table, view, None);
                trace.finish();
            }
        }
        if self.closing.replace(true) {
            self.terminal_wakeup(TerminalWake::Closing);
            return;
        }
        // Keep the original affine event/timer for close-only retirement. The
        // lifecycle disables it once the existing gate admits Application close.
        self.retire_fields(view);
        self.groups.borrow_mut().leave();
        view.invoke_retire_collection_overlays();
        // A request still held here has never entered Application. Return its
        // local state before sealing; accepted requests retain outcome ownership.
        let unsent = {
            let mut pending = self.pending.borrow_mut();
            let mut unsent = Vec::new();
            let mut index = 0;
            while index < pending.len() {
                if pending[index].request.is_some() {
                    unsent.push(pending.remove(index));
                } else {
                    index += 1
                }
            }
            unsent
        };
        for pending in unsent {
            self.not_admitted(pending.route);
        }
        let unsent_control = {
            let mut control = self.control.borrow_mut();
            if control.as_ref().is_some_and(|c| c.control.is_some()) {
                control.take()
            } else {
                None
            }
        };
        if let Some(control) = unsent_control {
            let _ = self.deletion.borrow_mut().not_admitted(control.original);
        }
        // Cancel queued/current bulk intent without finishing it. Any accepted
        // original reply is still reconciled before its scope may retire.
        self.table.actions.borrow_mut().cancel_all();
        self.selection.borrow_mut().cancel_all();
        self.selection.borrow_mut().seal_close();
        self.app.begin_collection_close();
        if self.action.borrow().is_none() {
            self.table.leave(view);
        }
        self.dense.borrow_mut().clear();
        self.queue_display.bind(None, None);
        view.set_queue_has_current(false);
        view.set_queue_loading(false);
        self.detail_model.clear_pages();
        self.catalog.borrow_mut().clear();
        self.destinations.borrow_mut().clear();
        view.set_playlist_rows(ModelRc::default());
        view.set_playlist_destinations(ModelRc::default());
        self.deletion.borrow_mut().cancel();
        if let Some(action) = self.action.borrow_mut().as_mut() {
            action.cancel();
        }
        if let Some(stage) = self.staging.borrow_mut().as_mut() {
            stage.retiring = true;
        }
        view.set_current_artwork(slint::Image::default());
        if let Err(error) = self.art.borrow_mut().begin_close() {
            self.error(format!("Artwork cleanup did not start: {error}"));
        }
        self.terminal_wakeup(TerminalWake::Closing);
    }
    /// Same original owners, terminal readback/retirement only. Closing is an
    /// idempotent edge; only the explicit UI Retry mints a new episode identity.
    pub fn terminal_wakeup(&self, wake: TerminalWake) {
        self.groups.borrow_mut().terminal_wakeup(wake);
        self.selection.borrow_mut().terminal_wakeup(wake);
        if let Some(action) = self.action.borrow_mut().as_mut() {
            action.terminal_wakeup(wake);
        }
        self.deletion.borrow_mut().terminal_wakeup(wake);
        self.art.borrow_mut().terminal_wakeup(wake);
        if let Some(stage) = self.staging.borrow_mut().as_mut() {
            if matches!(wake, TerminalWake::Closing | TerminalWake::SqlUnavailable) {
                stage.retiring = true;
            }
            if stage
                .recovery
                .admit(wake, stage.halted && !stage.unresolved_capture)
            {
                stage.halted = false;
                stage.retiring = true;
            }
        }
        if matches!(wake, TerminalWake::Retry(_))
            && let Some(owner) = self.keyboard_retirement.borrow_mut().as_mut()
        {
            owner.error = None;
        }
    }
    fn stage_failed(&self, error: &str) {
        if let Some(stage) = self.staging.borrow_mut().as_mut() {
            stage.retiring = true;
            stage.halted = true;
            let mut end = error.len().min(2048);
            while !error.is_char_boundary(end) {
                end -= 1;
            }
            stage.error = Some(error[..end].to_owned());
            stage.recovery.failed();
        }
    }
    fn retire_unsent_control(&self) {
        let control = {
            let mut control = self.control.borrow_mut();
            if control.as_ref().is_some_and(|c| c.control.is_some()) {
                control.take()
            } else {
                None
            }
        };
        if let Some(control) = control {
            let _ = self.deletion.borrow_mut().not_admitted(control.original);
        }
    }
    fn retire_unsent_sql(&self) {
        let unsent = {
            let mut pending = self.pending.borrow_mut();
            let mut unsent = Vec::new();
            let mut index = 0;
            while index < pending.len() {
                if pending[index].request.is_some() {
                    unsent.push(pending.remove(index));
                } else {
                    index += 1;
                }
            }
            unsent
        };
        for pending in unsent {
            self.not_admitted(pending.route);
        }
        self.retire_unsent_control();
    }
    /// Only genuine ownership release, never a successful intermediate RPC.
    /// Do not wake the releasing owner's own terminal recovery machine.
    fn owner_released(&self, released: ReleaseOwner) {
        let id = self
            .owner_progress
            .get()
            .checked_add(1)
            .expect("Owner progress identity exhausted");
        self.owner_progress.set(id);
        let wake = TerminalWake::OwnerProgress(id);
        if released != ReleaseOwner::Action
            && let Some(owner) = self.action.borrow_mut().as_mut()
        {
            owner.terminal_wakeup(wake);
        }
        if released != ReleaseOwner::Deletion {
            self.deletion.borrow_mut().terminal_wakeup(wake);
        }
        if released != ReleaseOwner::Artwork {
            self.art.borrow_mut().terminal_wakeup(wake);
        }
        if released != ReleaseOwner::Staging
            && let Some(stage) = self.staging.borrow_mut().as_mut()
            && stage
                .recovery
                .admit(wake, stage.halted && !stage.unresolved_capture)
        {
            stage.halted = false;
            stage.retiring = true;
        }
    }
    fn poll_artwork_join(&self) {
        let result = self.art.borrow_mut().poll_join();
        match result {
            Ok(done) => {
                self.observe_error(ErrorOwner::Artwork, None);
                if done && !self.art_closed.replace(true) {
                    self.owner_released(ReleaseOwner::Artwork);
                }
            }
            Err(error) => {
                self.observe_error(ErrorOwner::Artwork, Some(error.to_owned()));
                self.art_closed.set(false);
            }
        }
    }
    fn advance_sql_free_action(&self) {
        let unexpected = self.action.borrow_mut().as_mut().and_then(|action| {
            // Sticky SqlUnavailable permits only returning an unacquired or
            // exactly retired original grant, never another SQL request.
            action.next(&self.app).map(|(local, _request)| {
                action.not_admitted(local);
            })
        });
        if unexpected.is_some() {
            self.error("SQL-unavailable action requested work; the request was not submitted.");
        }
    }
    pub fn close_blocked(&self) -> Option<String> {
        if self.interaction_receipt_pending() {
            return Some("Original preparation terminal receipt consumption is pending; cleanup ownership is preserved.".into());
        }
        if let Some(error) = self.interaction_close_blocked() {
            return Some(error);
        }
        if let Some(error) = self.groups.borrow().blocked() {
            return Some(format!(
                "Group selection is blocked: {error}. Original ownership is preserved."
            ));
        }
        if let Some(error) = self.selection.borrow().reclaim_blocked() {
            return Some(format!(
                "Playlist scratch cleanup is blocked: {error}. Original cleanup ownership is preserved."
            ));
        }
        if let Some(error) = self
            .keyboard_retirement
            .borrow()
            .as_ref()
            .and_then(|o| o.error.clone())
        {
            return Some(error);
        }
        if let Some(stage) = self
            .staging
            .borrow()
            .as_ref()
            .filter(|s| s.recovery.disposition() == TerminalDisposition::PreservedFailure)
        {
            return Some(format!(
                "Captured playlist cleanup is blocked: {}. Original capture is preserved; retry cleanup when available.",
                stage.error.as_deref().unwrap_or("SQL unavailable")
            ));
        }
        if let Err(error) = self.app.queue_preparation_cleanup_status() {
            return Some(error.to_string());
        }
        let action = self.action.borrow().as_ref().is_some_and(|owner| {
            !owner.done() && owner.terminal_disposition() == TerminalDisposition::PreservedFailure
        });
        let deletion = !self.deletion.borrow().close_ready()
            && self.deletion.borrow().terminal_disposition()
                == TerminalDisposition::PreservedFailure;
        let artwork =
            self.art.borrow().terminal_disposition() == TerminalDisposition::PreservedFailure;
        (action || deletion || artwork || (self.fatal_sql.get() && !self.close_failure_ready())).then(||
            "Collection cleanup could not complete. Your data and recovery records are preserved.".to_owned())
    }
    fn recovery_available(&self) -> bool {
        if self.art.borrow().can_retry_cleanup() {
            return true;
        }
        if self.fatal_sql.get() {
            return false;
        }
        (!self.closing.get() && self.queue.can_retry_preferences(&self.app))
            || self.selection.borrow().can_retry_reclaim()
            || self.action.borrow().as_ref().is_some_and(|a| {
                a.blocked()
                    && a.observed_outcome()
                        != Some(kouphonic::collections::SnapshotOutcome::NotRetained)
            })
            || (!self.deletion.borrow().close_ready()
                && self.deletion.borrow().terminal_disposition()
                    == TerminalDisposition::PreservedFailure)
            || self
                .staging
                .borrow()
                .as_ref()
                .is_some_and(|s| s.halted && !s.unresolved_capture)
            || self
                .keyboard_retirement
                .borrow()
                .as_ref()
                .is_some_and(|k| k.error.is_some())
    }
    pub fn close_ready(&self) -> bool {
        self.close_failure_ready() && self.app.collection_close_ready()
    }
    /// Frontend drain proof for lifecycle's distinct failed Application teardown
    /// path. A retained Application preparation error is not successful close.
    /// Every frontend owner and the original artwork join must still retire.
    pub fn close_failure_ready(&self) -> bool {
        let no_rpc = self.pending.borrow().is_empty()
            && self.control.borrow().is_none()
            && self.catalog_completion.borrow().is_none();
        let owners = self.interaction_close_ready()
            && !self.interaction_receipt_pending()
            && self.table.actions.borrow().quiescent()
            && self.groups.borrow().close_ready()
            && self.selection.borrow().close_ready()
            && self.deletion.borrow().close_ready()
            && self.action.borrow().is_none()
            && self.keyboard.borrow().target().is_none()
            && self.keyboard_retirement.borrow().is_none()
            && self.staging.borrow().is_none();
        self.closing.get() && no_rpc && owners && self.art_closed.get()
    }
    pub fn artwork_cleanup_owner(&self) -> Rc<RefCell<Session>> {
        self.art.clone()
    }
    pub fn finish_renderer_retirement(&self) -> bool {
        self.detail_model.clear_pages();
        self.table.cells.retire();
        self.catalog.borrow_mut().clear();
        self.destinations.borrow_mut().clear();
        self.art.borrow_mut().finish_renderer_retirement()
    }
    #[cfg(test)]
    pub fn error_message(&self) -> Option<String> {
        self.last_error.borrow().as_ref().map(|e| e.message.clone())
    }
}
impl Drop for Coordinator {
    fn drop(&mut self) {
        self.continuation_timer.stop();
        if let Some(wake) = self.continuation.get_mut().as_ref() {
            wake.disable();
        }
    }
}
fn key(stamp: CollectionStamp) -> String {
    match stamp.id {
        CollectionId::Playlist(id) => format!("p:{}", id.get()),
        CollectionId::Queue(id) => format!("q:{}", id.get()),
    }
}
fn query(column: i32, descending: bool) -> Query {
    Query::ordered(
        "",
        match column {
            1 => SortColumn::Artist,
            2 => SortColumn::Album,
            3 => SortColumn::Date,
            _ => SortColumn::Title,
        },
        if descending {
            Direction::Descending
        } else {
            Direction::Ascending
        },
    )
    .expect("The fixed display query is valid")
}

// One current detail caption has its own <=512-byte scalar copy admission.
// Catalog projection leases may retire before dense page assembly starts.
fn detail_copy(row: &CollectionRow) -> CollectionRow {
    assert!(row.name.len() <= 512);
    CollectionRow {
        stamp: row.stamp,
        name: Arc::from(row.name.as_ref()),
        temporary: row.temporary,
        count: row.count,
        last_play_sequence: row.last_play_sequence,
        has_cursor: row.has_cursor,
    }
}

#[cfg(test)]
library_fixture_tests! {
    #[path = "../../dev/tests/collections_binding.rs"]
    mod tests;
}

#[cfg(test)]
#[path = "../../dev/tests/support/collection_reclaim_probe.rs"]
mod reclaim_probe;
#[cfg(test)]
use reclaim_probe::ReclaimProbe;

#[path = "collections_fields.rs"]
mod field_integration;
#[path = "group_selection.rs"]
mod group_checks;
#[path = "collections_groups.rs"]
mod group_integration;
#[path = "interaction_actions.rs"]
mod interaction_actions;
#[path = "interaction_binding.rs"]
mod interaction_binding;
#[path = "queue_follow_binding.rs"]
mod queue_follow_binding;
#[path = "queue_member_binding.rs"]
mod queue_member_binding;
#[cfg(feature = "row-input-diagnostics")]
#[path = "collections_row_diagnostics.rs"]
mod row_diagnostics;
#[cfg(test)]
library_fixture_tests! {
    #[path = "../../dev/tests/group_checks_root.rs"]
    mod group_checks_tests;
    #[path = "../../dev/tests/interaction_adapter_root.rs"]
    mod interaction_adapter_tests;
    #[path = "../../dev/tests/queue_interaction_components.rs"]
    mod queue_interaction_components;
    #[path = "../../dev/tests/group_overview_components.rs"]
    mod group_component_tests;
}
