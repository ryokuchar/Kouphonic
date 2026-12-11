// GPL-3.0-only. Final field/table/group composition under the original Coordinator.
use super::*;
use crate::ui::{
    FieldTableColumn, SearchFieldRow,
    field_display::FieldDisplay,
    field_groups_ui::{self, CatalogItem, CatalogStamp, GroupBrowser},
    field_table::{self, FieldRowsModel, HeaderAuthority, ProjectedPage},
    preferences_ui::{project_search_fields, search_fields},
};
use kouphonic::{
    application::DynamicReply,
    library_fields::{FieldId, FieldRegistry, SearchFields, projection::RegistryStamp},
    page::FieldUiBudget,
    query::GroupId,
};
use slint::SharedString;
use std::time::{Duration, Instant};

/// A repeated item tree can own the focused value control itself. Replacing its
/// rich model destroys that control even when the list's scalar extent survives.
/// Preserve such payloads while the logical window focus still names the owner.
/// Slint keeps this weak owner across OS deactivation; has-focus alone does not.
/// This deliberately includes other repeated controls and retains no new owner.
fn focused_delegate_requires_projection(view: &MainWindow) -> bool {
    use slint::private_unstable_api::re_exports::{ItemRc, WindowInner};
    let window = WindowInner::from_pub(view.window());
    let Ok(focus) = window.focus_item.try_borrow() else {
        return true;
    };
    focus.upgrade().is_some_and(|item| {
        !ItemRc::new_root(window.component()).is_root_item_of(item.item_tree())
    })
}

#[derive(Clone,Copy,Debug)]
pub(super) struct ValueVisit {
    track:TrackId, field:FieldId, ordinal:u32, database:u64,
    registry:RegistryStamp, proof:FieldActionProof, visit:u64, information:bool,
    row:i32, projection:Option<kouphonic::library_fields::projection::ProjectionStamp>, target_incarnation:Option<u64>,
    // Scalar identity only: SQL replies must not retain another rich projection.
    information_revision:Option<(u64,i32)>,
}
struct GroupOpen {
    token: SharedString,
    scope: SharedString,
    display: SharedString,
    document: FieldActionProof,
    visit: u64,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum ValueOrigin {
    Information,
    Track(field_table::RowHandle),
}
struct ValueOpen {
    intent: super::super::ValueIntent,
    origin: ValueOrigin,
    field: FieldId,
    proof: FieldActionProof,
    visit: u64,
}
// Presentation proof only. Original scope/action owners remain authoritative.
struct TrackContentKey {
    section: i32,
    detail_epoch: u64,
    source: s::Source,
    library: u64,
    registry: RegistryStamp,
    query_epoch: u64,
    display_epoch: u64,
}
fn same_content_source(a: &s::Source, b: &s::Source) -> bool {
    match (a, b) {
        (s::Source::Songs(a), s::Source::Songs(b)) => a == b,
        (s::Source::Members { stamp:a, query:qa, order:oa }, s::Source::Members { stamp:b, query:qb, order:ob }) => a == b && qa == qb && oa == ob,
        _ => false,
    }
}
fn track_content_viewport(view: &MainWindow) -> (u64, usize) {
    if view.get_section() == 4 {
        (view.get_detail_first_row().max(0) as u64, view.get_detail_visible_count().clamp(0, 240) as usize)
    } else {
        let height = view.get_song_row_height().max(28.0);
        let offset = (-view.get_song_scroll_y()).max(0.0);
        let first = (offset / height).floor() as u64;
        let end = ((offset + view.get_song_visible_height().max(0.0)) / height).ceil() as u64;
        (first, end.saturating_sub(first).min(240) as usize)
    }
}
#[derive(Default)]
struct TrackContent {
    request: Option<TrackContentKey>,
    accepted: Option<(s::ScopeStamp, kouphonic::library_fields::projection::ProjectionStamp)>,
    error: Option<String>,
}
// One validated edit may wait for a nonblocking snapshot read. It owns no SQL
// request or page; original document/visit/scope/query fences remain required.
struct PendingSearch {
    text: SharedString,
    context: SharedString,
    playlist: Option<[SharedString; 3]>,
    document: FieldActionProof,
    scope: s::ScopeStamp,
    before: Query,
    query: Query,
}
pub(super) struct PresentationRenewal {
    registry: Arc<FieldRegistry>,
    scope: s::ScopeStamp,
    query: Query,
    query_generation: u64,
    section: i32,
    order: MemberOrder,
    submitted: bool,
    proof: WidthCommitProof,
    held: Option<super::table_binding::WidthRetention>,
    request: Option<(u64, u64)>,
}
pub(super) struct Fields {
    window_seen: Cell<bool>,
    content: RefCell<TrackContent>,
    pub(super) renewal: RefCell<Option<PresentationRenewal>>,
    group_open: RefCell<Option<GroupOpen>>,
    value_open: RefCell<Option<ValueOpen>>,
    pub enabled: Cell<bool>,
    pub registry: RefCell<Option<Arc<FieldRegistry>>>,
    pub stamp: Cell<Option<RegistryStamp>>,
    pub query: RefCell<Query>,
    pub display: RefCell<FieldDisplay>,
    pub rows: Rc<FieldRowsModel>,
    pub budget: FieldUiBudget,
    pages: RefCell<[Option<Rc<ProjectedPage>>; 2]>,
    columns: RefCell<ModelRc<FieldTableColumn>>,
    pub browser: RefCell<GroupBrowser>,
    pub catalog: Cell<Option<CatalogStamp>>,
    pub catalog_wanted: Cell<bool>,
    catalog_deferred: Cell<bool>,
    pub catalog_after: Cell<Option<GroupId>>,
    pub(super) catalog_proof: Cell<Option<FieldActionProof>>,
    pub(super) group_scope_proof: Cell<Option<FieldActionProof>>,
    pub(super) group_operation_proof: Cell<Option<FieldActionProof>>,
    pub(super) group_identity: Cell<Option<(FieldId, RegistryStamp, u64)>>,
    document_seen: Cell<Option<FieldActionProof>>,
    scope_intent_document: Cell<Option<FieldActionProof>>,
    scope_intent_pending: Cell<bool>,
    document_serial: Cell<u64>,
    pub field: Cell<Option<FieldId>>,
    serial: Cell<u64>,
    rail_key: RefCell<String>,
    last_revision: Cell<u64>,
    header: RefCell<Option<HeaderProof>>,
    header_serial: Cell<u64>,
    songs_query: RefCell<Query>,
    pub(super) search_text: RefCell<String>,
    songs_search_text: RefCell<String>,
    pending_search: RefCell<Option<PendingSearch>>,
    search_due: Cell<Option<Instant>>,
    search_settings_initial: Cell<Option<SearchFields>>,
    search_serial: Cell<u64>,
    search_visit: RefCell<String>,
    search_view: Cell<(i32, bool)>,
    entering_group: Cell<bool>,
}
impl Fields {
    pub fn new(budget: kouphonic::page::PageBudget) -> Self {
        Self {
            window_seen: Cell::new(false),
            content: RefCell::new(TrackContent::default()),
            renewal: RefCell::new(None),
            group_open: RefCell::new(None),
            value_open: RefCell::new(None),
            enabled: Cell::new(false),
            registry: RefCell::new(None),
            stamp: Cell::new(None),
            query: RefCell::new(
                Query::for_field("", FieldId::TITLE, Direction::Ascending).unwrap(),
            ),
            display: RefCell::new(FieldDisplay::new(budget)),
            rows: Rc::default(),
            budget: FieldUiBudget::default(),
            pages: RefCell::new([None, None]),
            columns: RefCell::new(ModelRc::default()),
            browser: RefCell::new(GroupBrowser::default()),
            catalog: Cell::new(None),
            catalog_wanted: Cell::new(false),
            catalog_deferred: Cell::new(false),
            catalog_after: Cell::new(None),
            catalog_proof: Cell::new(None),
            group_scope_proof: Cell::new(None),
            group_operation_proof: Cell::new(None),
            group_identity: Cell::new(None),
            document_seen: Cell::new(None),
            scope_intent_document: Cell::new(None),
            scope_intent_pending: Cell::new(false),
            document_serial: Cell::new(0),
            field: Cell::new(None),
            serial: Cell::new(0),
            rail_key: RefCell::new(String::new()),
            last_revision: Cell::new(0),
            header: RefCell::new(None),
            header_serial: Cell::new(0),
            songs_query: RefCell::new(
                Query::for_field("", FieldId::TITLE, Direction::Ascending).unwrap(),
            ),
            search_text: RefCell::new(String::new()),
            songs_search_text: RefCell::new(String::new()),
            pending_search: RefCell::new(None),
            search_due: Cell::new(None),
            search_settings_initial: Cell::new(None),
            search_serial: Cell::new(0),
            search_visit: RefCell::new(String::new()),
            search_view: Cell::new((-1, false)),
            entering_group: Cell::new(false),
        }
    }
}
impl Coordinator {
    pub(super) fn begin_track_content(
        &self, view: &MainWindow, source: &s::Source, library: u64,
        query_epoch: u64, display_epoch: u64,
    ) {
        let Some(registry) = self.fields.stamp.get() else { return };
        let detail_epoch = if view.get_section() == 4 { self.detail_epoch.get() } else { 0 };
        let mut content = self.fields.content.borrow_mut();
        // Preserve a terminal error until a replacement actually admits a scope,
        // rather than hiding it behind an automatically queued read retry.
        let same = content.request.as_ref().is_some_and(|old| {
            old.section == view.get_section() && old.detail_epoch == detail_epoch
                && old.library == library && old.registry == registry
                && same_content_source(&old.source, source)
        });
        if !same { content.error = None; }
        content.accepted = None;
        content.request = Some(TrackContentKey {
            section: view.get_section(), detail_epoch,
            source: source.clone(), library, registry, query_epoch, display_epoch,
        });
        #[cfg(feature = "row-input-diagnostics")]
        nt::record(nt::Kind::ScopeIntent,display_epoch,[view.get_section() as u64,query_epoch,library,registry.incarnation]);
        view.set_track_content_state(super::super::TrackContentState::Pending);
    }
    pub(super) fn fail_track_content(&self, error: &str) {
        self.fields.content.borrow_mut().error = Some(error.chars().take(2048).collect());
    }
    fn accept_track_content(&self, scope: s::ScopeStamp) {
        let mut content = self.fields.content.borrow_mut();
        let Some(key) = content.request.as_ref() else { return };
        if key.query_epoch != scope.token.query_epoch()
            || key.display_epoch != scope.token.display_epoch()
            || key.library != scope.library_revision
        { return; }
        let Some(projection) = self.fields.display.borrow().stamp() else { return };
        if projection.registry != key.registry { return; }
        content.accepted = Some((scope, projection));
        content.error = None;
    }
    fn renew_track_content(&self, scope: s::ScopeStamp) {
        // Called only after the original transactional width-renewal adoption.
        let mut content = self.fields.content.borrow_mut();
        if let (Some(key), Some(registry)) = (content.request.as_mut(), self.fields.stamp.get()) {
            key.query_epoch = scope.token.query_epoch();
            key.display_epoch = scope.token.display_epoch();
            key.library = scope.library_revision;
            key.registry = registry;
        }
        drop(content);
        self.accept_track_content(scope);
    }
    pub(super) fn publish_track_content(&self, view: &MainWindow, snapshot: &ApplicationSnapshot) {
        use super::super::TrackContentState as State;
        let set = |state, error: &str| {
            #[cfg(feature = "row-input-diagnostics")]
            if state != State::Populated { nt::marker(None); }
            view.set_track_content_error(error.into());
            view.set_track_content_state(state);
        };
        #[cfg(feature = "row-input-diagnostics")]
        if !view.get_track_viewport_active() { nt::marker(None); }
        if self.closing.get() || !matches!(view.get_section(), 0 | 4) {
            set(State::Inactive, ""); return;
        }
        if let Some(error) = snapshot.library_failure.as_ref() {
            set(State::Failed, error.as_ref()); return;
        }
        if !self.fields.enabled.get() {
            // No packed-scope proof exists yet. A legacy model's length cannot
            // establish a current empty or populated packed viewport.
            set(State::Pending, "");
            return;
        }
        let content = self.fields.content.borrow();
        let Some(key) = content.request.as_ref() else { set(State::Pending, ""); return };
        let source_current = self.scope_source.borrow().as_ref()
            .is_some_and(|source| same_content_source(source, &key.source));
        let query = match &key.source { s::Source::Songs(q) | s::Source::Members { query:q, .. } => q };
        let member_current = match &key.source {
            s::Source::Members { stamp, .. } => self.detail.borrow().as_ref().is_some_and(|row| row.stamp == *stamp),
            _ => true,
        };
        let detail_epoch = if view.get_section() == 4 { self.detail_epoch.get() } else { 0 };
        if key.section != view.get_section() || key.detail_epoch != detail_epoch
            || key.library != snapshot.database_generation || Some(key.registry) != snapshot.fields.stamp
            || !snapshot.fields.ready() || !source_current || !member_current
            || query != &*self.fields.query.borrow()
        { set(State::Pending, ""); return; }
        if let Some(error) = content.error.as_ref() {
            set(State::Failed, error); return;
        }
        let Some((scope, projection)) = content.accepted else { set(State::Pending, ""); return };
        let display = self.fields.display.borrow();
        if self.table.live.get() != Some(scope) || display.stamp() != Some(projection)
            || scope.token.query_epoch() != key.query_epoch || scope.token.display_epoch() != key.display_epoch
        { set(State::Pending, ""); return; }
        if let Some(error) = display.error.as_ref() { set(State::Failed, error); return; }
        let Some(total) = display.count else { set(State::Pending, ""); return };
        if total == 0 {
            set(if matches!(&key.source, s::Source::Songs(q) if q.search().is_empty() && q.group().is_none()) {
                State::EmptyLibrary
            } else if matches!(&key.source, s::Source::Members { query:q, .. } if q.search().is_empty() && q.group().is_none()) {
                State::EmptyPlaylist
            } else { State::EmptyResult }, "");
            return;
        }
        if !view.get_track_viewport_active() {
            // Coverage has no exposed meaning while covered; retain the last
            // valid state and owner, without recording a new visible endpoint.
            return;
        }
        let (first, visible) = track_content_viewport(view);
        let end = first.saturating_add(visible as u64).min(total);
        let covered = visible > 0 && first < end && (first..end).all(|rank| {
            self.fields.rows.handle(rank).is_some_and(|row| row.stamp == projection)
        });
        set(if covered { State::Populated } else { State::Pending }, "");
        #[cfg(feature = "row-input-diagnostics")]
        if covered { nt::marker(Some(nt::Marker { visit:key.display_epoch,publication:display.revision,scope:scope.token.table_scope(),display:scope.token.display_epoch() })); }
    }
    pub(super) fn field_document(&self) -> Option<FieldActionProof> {
        self.fields.document_seen.get()
    }
    pub(super) fn field_scope_intent(&self, proof: Option<FieldActionProof>) {
        self.fields.scope_intent_document.set(proof);
        self.fields.scope_intent_pending.set(true);
    }
    pub(super) fn take_scope_document(
        &self,
        snapshot: &ApplicationSnapshot,
    ) -> Option<FieldActionProof> {
        if self.fields.scope_intent_pending.replace(false) {
            self.fields.scope_intent_document.take()
        } else {
            snapshot.fields.action_proof()
        }
    }
    fn remember_songs_query(&self, view: &MainWindow) {
        if view.get_section() == 0 && !view.get_group_tracks() {
            *self.fields.songs_query.borrow_mut() = self.fields.query.borrow().clone();
            *self.fields.songs_search_text.borrow_mut() = self.fields.search_text.borrow().clone();
        }
    }
    pub(super) fn search_navigation(&self, view: &MainWindow) {
        self.fields.pending_search.borrow_mut().take();
        self.fields.value_open.borrow_mut().take();
        self.fields.search_due.set(None);
        self.fields.search_settings_initial.set(None);
        view.set_search_settings_open(false);
        let section = view.get_section();
        if section == 0 && !self.fields.entering_group.replace(false) {
            view.set_group_tracks(false);
        }
        if section == 0 && !view.get_group_tracks() {
            *self.fields.query.borrow_mut() = self.fields.songs_query.borrow().clone()
                .with_search_fields(search_fields(view));
            *self.fields.search_text.borrow_mut() = self.fields.songs_search_text.borrow().clone();
        }
        let serial = self
            .fields
            .search_serial
            .get()
            .checked_add(1)
            .expect("Search visit identity exhausted");
        self.fields.search_serial.set(serial);
        *self.fields.search_visit.borrow_mut() = if matches!(section, 0 | 4) {
            format!("search:{serial}")
        } else {
            String::new()
        };
        self.fields
            .search_view
            .set((section, view.get_group_tracks()));
        self.project_search(view);
    }
    fn project_search(&self, view: &MainWindow) {
        // Query owns the normalized SQL predicate. The edit owns the exact
        // accepted user text, so equal owner polls do not rewrite case/caret.
        let text = self.fields.search_text.borrow().clone();
        let context = self.fields.search_visit.borrow();
        if view.get_section() == 4 {
            view.set_playlist_search_text(text.into());
            view.set_playlist_search_context(context.as_str().into());
            view.set_field_search_context("".into());
        } else if view.get_section() == 0 {
            view.set_field_search_text(text.into());
            view.set_field_search_context(context.as_str().into());
            view.set_playlist_search_context("".into());
        } else {
            view.set_field_search_context("".into());
            view.set_playlist_search_context("".into());
        }
    }
    fn search_display_healthy(&self) -> bool {
        // Equal filters may reuse a healthy or loading projection. A terminal
        // failure needs the explicit search's normal scope replacement: only
        // its accepted bind may clear the failure and resume page demand.
        self.fields.display.borrow().error.is_none()
            && self.fields.content.borrow().error.is_none()
    }
    fn search_control_current(&self, view: &MainWindow) -> bool {
        view.get_ready()
            && view.get_main_content_visible()
            && ((view.get_section() == 0 && view.get_songs_visible())
                || (view.get_section() == 4 && view.get_detail_available()))
            && !view.get_closing()
            && !self.closing.get()
            && !view.get_table_modal_blocked()
            && !view.get_collection_busy()
            && !view.get_sort_pending()
            && self.table.selection_ready()
            && self.fields.renewal.borrow().is_none()
            && self.field_document().is_some()
    }
    fn search_snapshot_current(&self, snapshot: &ApplicationSnapshot) -> bool {
        snapshot.state == ApplicationState::Ready
            && snapshot.fields.action_proof().is_some()
            && snapshot.fields.action_proof() == self.field_document()
            && snapshot.fields.stamp == self.fields.stamp.get()
            && self.table.live.get().is_some_and(|scope| {
                scope.library_revision == snapshot.database_generation
            })
    }
    fn search_visit_current(&self, view: &MainWindow, context: &str) -> bool {
        matches!(view.get_section(), 0 | 4)
            && !context.is_empty()
            && context == self.fields.search_visit.borrow().as_str()
            && self.fields.search_view.get() == (view.get_section(), view.get_group_tracks())
    }

    fn service_search_edit(&self, view: &MainWindow, snapshot: &ApplicationSnapshot) {
        if self.fields.search_due.get().is_none_or(|due| due > Instant::now())
            || !self.search_control_current(view)
            || !self.search_snapshot_current(snapshot)
        {
            return;
        }
        let playlist = if view.get_section() == 4 {
            let Some(scope) = self.table.live.get() else { return };
            if !self.detail.borrow().as_ref().is_some_and(|detail| scope.collection == Some(detail.stamp)) {
                return;
            }
            Some([view.get_detail_token(), view.get_table_scope(), view.get_table_display()])
        } else {
            None
        };
        self.fields.search_due.set(None);
        let context = SharedString::from(self.fields.search_visit.borrow().as_str());
        self.submit_search(view, view.get_search_draft(), context, playlist, Some(snapshot));
    }

    fn open_search_settings(&self, view: &MainWindow, context: &str) {
        if !self.search_visit_current(view, context)
            || !view.get_main_content_visible()
            || view.get_table_modal_blocked()
            || view.get_closing()
            || !view.get_ready()
            || !view.get_fields_available()
        {
            return;
        }
        let registry = self.fields.registry.borrow();
        let Some(registry) = registry.as_deref() else { return };
        let selected = search_fields(view).active(registry);
        self.fields.search_settings_initial.set(Some(selected));
        let rows = registry.fields.iter().map(|field| SearchFieldRow {
            token: field.id.get().to_string().into(),
            label: field.name.as_str().into(),
            checked: selected.contains(field.id),
        }).collect::<Vec<_>>();
        view.set_search_field_rows(ModelRc::from(Rc::new(slint::VecModel::from(rows))));
        view.invoke_retire_table_keyboard();
        view.invoke_retire_table_presses();
        view.invoke_show_search_settings();
    }

    fn toggle_search_field(&self, view: &MainWindow, token: &str, checked: bool) {
        if !view.get_search_settings_open() || view.get_closing() || self.fields.search_settings_initial.get().is_none() {
            return;
        }
        let model = view.get_search_field_rows();
        let Some(rows) = model.as_any().downcast_ref::<slint::VecModel<SearchFieldRow>>() else { return };
        let Some((index, mut row)) = rows.iter().enumerate().find(|(_, row)| row.token == token) else { return };
        if row.checked == checked {
            return;
        }
        if !checked && rows.iter().filter(|row| row.checked).take(2).count() < 2 {
            return;
        }
        row.checked = checked;
        rows.set_row_data(index, row);
    }

    fn close_search_settings(&self, view: &MainWindow, context: &str, jump: bool) {
        let Some(before) = self.fields.search_settings_initial.take() else { return };
        if !self.search_visit_current(view, context) {
            return;
        }
        let registry = self.fields.registry.borrow();
        let Some(registry) = registry.as_deref() else { return };
        let ids = view.get_search_field_rows().iter()
            .filter(|row| row.checked)
            .filter_map(|row| row.token.parse().ok().and_then(|value| FieldId::new(value).ok()))
            .collect::<Vec<_>>();
        let Ok(after) = SearchFields::try_from(ids) else { return };
        let after = after.active(registry);
        let changed = before != after;
        if changed {
            project_search_fields(view, after);
        }
        let draft = view.get_search_draft();
        if jump {
            // Navigation retires the current search visit. Songs retains its
            // valid draft for the return visit without querying a hidden table.
            if view.get_section() == 0 && !view.get_group_tracks()
                && let Ok(query) = self.fields.query.borrow().with_search(&draft)
            {
                *self.fields.songs_query.borrow_mut() = query.with_search_fields(after);
                *self.fields.songs_search_text.borrow_mut() = draft.to_string();
            }
            return;
        }
        if changed && !draft.is_empty() {
            self.fields.search_due.set(Some(Instant::now()));
        }
    }

    fn submit_search(
        &self,
        view: &MainWindow,
        text: SharedString,
        context: SharedString,
        playlist: Option<[SharedString; 3]>,
        snapshot: Option<&ApplicationSnapshot>,
    ) {
        if let Some(snapshot) = snapshot
            && !self.search_snapshot_current(snapshot)
        {
            self.error(if playlist.is_some() {
                "The Playlist search changed. Use its current search control."
            } else {
                "The search visit changed. Use its current search control."
            });
            return;
        }
        let before = self.fields.query.borrow().clone();
        let query = match before.with_search(&text) {
            Ok(query) => query.with_search_fields(search_fields(view)),
            Err(error) => {
                self.error(error.to_string());
                return;
            }
        };
        // The callback has checked these local owners without yielding.
        let (Some(document), Some(scope)) = (self.field_document(), self.table.live.get()) else {
            return;
        };
        let pending = PendingSearch {
            text,
            context,
            playlist,
            document,
            scope,
            before,
            query,
        };
        self.fields.pending_search.borrow_mut().take();
        if let Some(snapshot) = snapshot {
            self.complete_search(view, pending, snapshot);
        } else {
            // Busy is not stale. Coalesce to one bounded, validated edit and
            // service it on the next original owner presentation. No UI wait,
            // cached-snapshot authority, extra poll or duplicate SQL owner.
            *self.fields.pending_search.borrow_mut() = Some(pending);
        }
    }
    fn complete_search(
        &self,
        view: &MainWindow,
        pending: PendingSearch,
        snapshot: &ApplicationSnapshot,
    ) {
        let playlist = pending.playlist.is_some();
        let current = self.search_control_current(view)
            && self.search_snapshot_current(snapshot)
            && self.field_document() == Some(pending.document)
            && self.table.live.get() == Some(pending.scope)
            && *self.fields.query.borrow() == pending.before
            && !pending.context.is_empty()
            && pending.context.as_str() == self.fields.search_visit.borrow().as_str()
            && if let Some([token, scope, display]) = pending.playlist.as_ref() {
                view.get_section() == 4
                    && *token == view.get_detail_token()
                    && *scope == view.get_table_scope()
                    && *display == view.get_table_display()
                    && self.detail.borrow().as_ref().is_some_and(|detail| {
                        pending.scope.collection == Some(detail.stamp)
                    })
            } else {
                view.get_section() == 0
            };
        if !current {
            self.error(if playlist {
                "The Playlist search changed. Use its current search control."
            } else {
                "The search visit changed. Use its current search control."
            });
            return;
        }
        *self.fields.search_text.borrow_mut() = pending.text.to_string();
        if pending.query == pending.before && self.search_display_healthy() {
            if playlist {
                self.project_search(view);
            } else {
                self.remember_songs_query(view);
            }
            return;
        }
        self.field_scope_intent(Some(pending.document));
        *self.fields.query.borrow_mut() = pending.query;
        if playlist {
            self.revoke_header(view);
        } else {
            self.remember_songs_query(view);
        }
        self.scope_spec.borrow_mut().take();
        self.table.leave(view);
        self.retire_field_rows(view);
        if playlist {
            self.project_search(view);
        }
    }
    pub(super) fn revoke_header(&self, view: &MainWindow) {
        self.fields.header.borrow_mut().take();
        view.set_table_header_authority("".into());
    }
    pub(crate) fn header_document(&self, authority: &str) -> Option<FieldActionProof> {
        self.fields
            .header
            .borrow()
            .as_ref()
            .filter(|p| p.key() == authority)
            .map(|p| p.action_document)
    }
    fn commit_width(
        &self,
        token: &str,
        width: f32,
        scope: &str,
        authority: &str,
    ) -> slint::SharedString {
        let Some(view) = self.view.upgrade() else {
            return Default::default();
        };
        let result = self
            .field_header(&view)
            .and_then(|h| h.resize(token, width, scope, authority));
        let (field, width) = match result {
            Ok(value) => value,
            Err(error) => {
                self.error(error);
                return Default::default();
            }
        };
        let Some(snapshot) = self.app.snapshot() else {
            return Default::default();
        };
        if snapshot.metadata.save_pending
            || snapshot.metadata.save_uncertain
            || self.fields.renewal.borrow().is_some()
        {
            return Default::default();
        }
        let Some(header) = self.fields.header.borrow().clone() else {
            return Default::default();
        };
        let mut expected = header.registry.as_ref().clone();
        let Some(definition) = expected.fields.iter_mut().find(|f| f.id == field) else {
            return Default::default();
        };
        if definition.width == width {
            *self.fields.header.borrow_mut() = Some(header);
            return Default::default();
        }
        definition.width = width;
        let expected = match expected.saved_after(&header.registry) {
            Ok(value) => Arc::new(value),
            Err(error) => {
                self.error(error.to_string());
                return Default::default();
            }
        };
        if !expected.preserves_selection_from(&header.registry) {
            self.error("The width request changed field semantics.");
            return Default::default();
        }
        let result = view.invoke_field_width_save(token.into(), i32::from(width), authority.into());
        let Some(request_id) = result
            .parse::<u64>()
            .ok()
            .filter(|id| *id != 0 && result.as_str() == id.to_string())
        else {
            *self.fields.header.borrow_mut() = Some(header);
            return Default::default();
        };
        view.set_table_header_authority("".into());
        self.fields.header.borrow_mut().take();
        let proof = WidthCommitProof {
            header,
            request_id,
            baseline: snapshot.metadata.saved.clone(),
            count: self.table_total.get().unwrap_or(0),
        };
        let held = if self.fields.display.borrow().width_quiescent()
            && !self
                .pending
                .borrow()
                .iter()
                .any(|p| matches!(p.route, Route::FieldDisplay(_)))
        {
            match self.table.suspend_width(&view, &proof) {
                Ok(held) => {
                    if self.art.borrow_mut().suspend_width(&proof).is_ok() {
                        Some(held)
                    } else {
                        self.table.discard_width(&view, held);
                        None
                    }
                }
                Err(_) => None,
            }
        } else {
            None
        };
        if held.is_none() {
            self.table.suspend_presentation(&view);
        }
        let renewal = PresentationRenewal {
            registry: expected,
            scope: proof.old_scope(),
            query: proof.header.query().clone(),
            query_generation: snapshot.query_generation,
            section: view.get_section(),
            order: proof.header.order(),
            submitted: false,
            proof,
            held,
            request: None,
        };
        *self.fields.renewal.borrow_mut() = Some(renewal);
        result
    }
    pub(super) fn discard_width_renewal(&self, view: &MainWindow) {
        let renewal = self.fields.renewal.borrow_mut().take();
        if let Some(renewal) = renewal {
            if let Some(held) = renewal.held {
                self.table.discard_width(view, held);
            }
            view.invoke_table_width_outcome(renewal.proof.request_id.to_string().into(), 2);
            self.table.leave(view);
            self.art.borrow_mut().rebind(None);
            self.scope_spec.borrow_mut().take();
        }
    }
    pub(super) fn accept_width_rebound(
        &self,
        view: &MainWindow,
        local: u64,
        summary: s::CheckedSummary,
        current: bool,
    ) -> Result<(), String> {
        let snapshot = self.app.snapshot();
        let valid = current
            && snapshot.as_ref().is_some_and(|snapshot| {
                self.fields.renewal.borrow().as_ref().is_some_and(|r| {
                    let old = r.proof.old_scope();
                    r.request == Some((local, summary.stamp.token.display_epoch()))
                        && old.token.table_scope() == summary.stamp.token.table_scope()
                        && old.token.query_epoch() == summary.stamp.token.query_epoch()
                        && old.library_revision == summary.stamp.library_revision
                        && old.collection == summary.stamp.collection
                        && summary.total_count == Some(r.proof.count)
                        && !summary.all_pending
                        && !summary.range_pending
                        && self.section.get() == r.section
                        && view.get_section() == r.section
                        && *self.fields.query.borrow() == r.query
                        && snapshot.query_generation == r.query_generation
                        && snapshot.database_generation == old.library_revision
                        && (if r.section == 4 {
                            self.detail_order.get()
                        } else {
                            MemberOrder::Sorted
                        }) == r.order
                        && snapshot.metadata.save_request == r.proof.request_id
                        && !snapshot.metadata.save_pending
                        && !snapshot.metadata.save_uncertain
                        && !snapshot.metadata.save_readback_pending
                        && snapshot.metadata.save_durable
                        && !Arc::ptr_eq(&snapshot.metadata.saved, &r.proof.baseline)
                        && snapshot.metadata.saved.registry().ok().as_ref()
                            == Some(r.registry.as_ref())
                        && snapshot.fields.ready()
                        && snapshot.fields.registry.as_deref() == Some(r.registry.as_ref())
                        && self.fields.stamp.get() == snapshot.fields.stamp
                        && self
                            .fields
                            .registry
                            .borrow()
                            .as_ref()
                            .zip(snapshot.fields.registry.as_ref())
                            .is_some_and(|(a, b)| Arc::ptr_eq(a, b))
                        && self.action.borrow().is_none()
                        && self.staging.borrow().is_none()
                        && !self.closing.get()
                        && !view.get_closing()
                })
            });
        // Always drain the original matching reply. Invalid proof cannot promote
        // its returned scope or held pixels into current action authority.
        self.table
            .accept(view, local, &s::Response::Rebound(summary))?;
        if !valid {
            self.discard_width_renewal(view);
            self.table.leave(view);
            self.scope_spec.borrow_mut().take();
            return Ok(());
        }
        let snapshot = snapshot.expect("Validated width acknowledgment snapshot");
        let renewal = self
            .fields
            .renewal
            .borrow_mut()
            .take()
            .expect("Validated width renewal");
        let adoption = WidthAdoption {
            basis: CellBasis {
                scope: summary.stamp,
                projection: kouphonic::library_fields::projection::ProjectionStamp {
                    registry: snapshot.fields.stamp.expect("Ready registry"),
                    display_generation: summary.stamp.token.display_epoch(),
                    ..renewal.proof.old_projection()
                },
                query: renewal.query,
                order: renewal.order,
            },
            registry: snapshot
                .fields
                .registry
                .clone()
                .expect("Ready registry owner"),
            _document: snapshot
                .fields
                .registry_document
                .clone()
                .expect("Ready document owner"),
            _saved: snapshot.metadata.saved.clone(),
            proof: renewal.proof,
        };
        let preflight = self
            .fields
            .display
            .borrow()
            .can_rebind_width(&adoption)
            .is_ok()
            && self.fields.rows.width_preflight(&adoption).is_ok()
            && self.art.borrow().width_preflight(&adoption).is_ok();
        let retained = if let Some(held) = renewal.held {
            if preflight
                && self.table.width_preflight(&held, &adoption).is_ok()
                && self
                    .fields
                    .display
                    .borrow_mut()
                    .rebind_width(&adoption)
                    .is_ok()
                && self.fields.rows.rebind_width(&adoption).is_ok()
                && self.art.borrow_mut().adopt_width(&adoption).is_ok()
            {
                // All validation completes before any new actionable table scope.
                match self.table.adopt_width(view, held, &adoption) {
                    Ok(()) => true,
                    Err((_, held)) => {
                        self.table.discard_width(view, held);
                        false
                    }
                }
            } else {
                self.table.discard_width(view, held);
                false
            }
        } else {
            false
        };
        if !retained {
            self.table.adopt_rebound(view, summary);
            self.art.borrow_mut().rebind(Some(summary.stamp));
            self.bind_field_display(view, summary.stamp)?;
        }
        self.renew_track_content(summary.stamp);
        self.fields
            .last_revision
            .set(self.fields.display.borrow().revision);
        // The suspended artwork owner has no current demand. Renew it under
        // the adopted scope even when the visible identity intersection is equal.
        self.artwork_edge.set(0);
        self.checked.set(summary.checked_count);
        self.table_total.set(summary.total_count);
        self.summary_dirty.set(true);
        view.invoke_table_width_outcome(adoption.request_id().to_string().into(), 1);
        Ok(())
    }
    pub(super) fn field_callbacks(owner: &Rc<Self>, view: &MainWindow) {
        Self::group_check_callbacks(owner, view);
        macro_rules! cb {($method:ident,|$o:ident $(,$arg:ident)*|$body:block)=>{{let weak=Rc::downgrade(owner);view.$method(move|$($arg),*|{let Some($o)=weak.upgrade()else{return};if $o.closing.get(){return}$body});}}}
        cb!(on_field_sort, |o, token, scope, display| {
            let Some(v) = o.view.upgrade() else { return };
            match o
                .field_header(&v)
                .and_then(|h| h.sort(&token, &scope, &display))
            {
                Ok(query) => {
                    o.field_scope_intent(o.field_document());
                    *o.fields.query.borrow_mut() = query;
                    o.remember_songs_query(&v);
                    o.revoke_header(&v);
                    o.detail_order.set(MemberOrder::Sorted);
                    o.scope_spec.borrow_mut().take();
                    o.table.leave(&v);
                    o.retire_field_rows(&v);
                }
                Err(e) => o.error(e),
            }
        });
        {
            let weak = Rc::downgrade(owner);
            view.on_field_column_resized(move |token, width, scope, authority| {
                let Some(o) = weak.upgrade() else {
                    return Default::default();
                };
                o.commit_width(&token, width, &scope, &authority)
            });
        }
        cb!(on_field_search, |o, text, context| {
            let Some(v) = o.view.upgrade() else { return };
            if !o.search_control_current(&v)
                || v.get_section() != 0
                || context.is_empty()
                || context.as_str() != o.fields.search_visit.borrow().as_str()
            {
                o.error("The search visit changed. Use its current search control.");
                return;
            }
            o.fields.search_due.set(None);
            let snapshot = o.app.snapshot();
            o.submit_search(&v, text, context, None, snapshot.as_ref());
        });
        cb!(on_playlist_search, |o, text, token, scope, display, context| {
            let Some(v) = o.view.upgrade() else { return };
            let valid = o.search_control_current(&v)
                && v.get_section() == 4
                && !context.is_empty()
                && context.as_str() == o.fields.search_visit.borrow().as_str()
                && token == v.get_detail_token()
                && scope == v.get_table_scope()
                && display == v.get_table_display()
                && o.table.live.get().is_some_and(|scope| {
                    o.detail.borrow().as_ref().is_some_and(|detail| {
                        scope.collection == Some(detail.stamp)
                    })
                });
            if !valid {
                o.error("The Playlist search changed. Use its current search control.");
                return;
            }
            o.fields.search_due.set(None);
            let snapshot = o.app.snapshot();
            o.submit_search(&v, text, context, Some([token, scope, display]), snapshot.as_ref());
        });
        cb!(on_search_edited, |o, context| {
            let Some(v) = o.view.upgrade() else { return };
            if o.search_visit_current(&v, &context) && !v.get_table_modal_blocked() {
                o.fields.pending_search.borrow_mut().take();
                o.fields.search_due.set(Some(Instant::now() + Duration::from_secs(1)));
            }
        });
        cb!(on_search_settings_requested, |o, context| {
            if let Some(v) = o.view.upgrade() {
                o.open_search_settings(&v, &context);
            }
        });
        cb!(on_search_field_toggled, |o, token, checked| {
            if let Some(v) = o.view.upgrade() && !v.get_collection_recovery_visible() {
                o.toggle_search_field(&v, &token, checked);
            }
        });
        cb!(on_search_settings_closed, |o, context, jump| {
            if let Some(v) = o.view.upgrade() && !v.get_search_settings_open() {
                o.close_search_settings(&v, &context, jump);
            }
        });
        cb!(on_group_field, |o, token, scope, display| {
            let Some(v) = o.view.upgrade() else { return };
            if !v.get_ready() || v.get_closing() || v.get_table_modal_blocked() {
                return;
            }
            if o.field_document().is_none() {
                o.error("The field document is synchronizing.");
                return;
            }
            if v.get_group_scope() != scope || v.get_group_display() != display {
                return;
            }
            let id = super::super::field_settings::parse_id(&token);
            match id {
                Ok(FieldId::TITLE) => {
                    o.field_scope_intent(o.field_document());
                    *o.fields.query.borrow_mut() =
                        Query::for_field("", FieldId::TITLE, Direction::Ascending).unwrap();
                    o.fields.field.set(None);
                    v.set_group_tracks(false);
                    v.invoke_navigate(0);
                    o.scope_spec.borrow_mut().take();
                    o.table.leave(&v);
                    o.retire_field_rows(&v);
                }
                Ok(id) => {
                    if o.fields
                        .registry
                        .borrow()
                        .as_ref()
                        .is_some_and(|r| r.field(id).is_some_and(|f| f.sidebar))
                    {
                        o.fields.field.set(Some(id));
                        v.invoke_navigate(5);
                        o.request_group_catalog(&v, None);
                    }
                }
                Err(e) => o.error(e.to_string()),
            }
        });
        cb!(on_metadata_value, |o, intent| { o.open_metadata_value(intent); });
        cb!(on_group_opened, |o, token, scope, display| {
            o.open_group(token, scope, display);
        });
        cb!(on_group_more, |o, scope, display| {
            if let Some(v) = o.view.upgrade()
                && v.get_section() == 5
                && v.get_group_scope() == scope
                && v.get_group_display() == display
                && !o.fields.browser.borrow().loading
            {
                let after = o.fields.browser.borrow().next_after;
                if after.is_some() {
                    o.request_group_catalog(&v, after);
                }
            }
        });
        cb!(on_group_retry, |o, scope, display| {
            if let Some(v) = o.view.upgrade()
                && v.get_section() == 5
                && v.get_group_scope() == scope
                && v.get_group_display() == display
            {
                o.groups.borrow_mut().retry_read();
                o.request_group_catalog(&v, o.fields.catalog_after.get());
            }
        });
        cb!(on_group_back, |o| {
            if let Some(v) = o.view.upgrade() {
                v.invoke_navigate(5);
                o.table.leave(&v);
                o.scope_spec.borrow_mut().take();
                o.retire_field_rows(&v);
                // A detail visit never revives a prior overview action stamp.
                o.request_group_catalog(&v, None);
            }
        });
    }
    fn field_header(&self, view: &MainWindow) -> Result<HeaderAuthority, String> {
        if !self.table.selection_ready()
            || !self.table.summary_current.get()
            || self.table_total.get().is_none()
        {
            return Err("Field header action is busy".into());
        }
        let snapshot = self
            .app
            .snapshot()
            .ok_or("Application presentation is busy")?;
        let proof = self.fields.header.borrow();
        let proof = proof
            .as_ref()
            .filter(|p| self.header_current(view, &snapshot, p))
            .ok_or("Field header authority changed")?;
        HeaderAuthority::new(
            proof.projection(),
            &view.get_table_scope(),
            proof.key(),
            proof.registry(),
            proof.query().clone(),
        )
    }
    fn header_current(
        &self,
        view: &MainWindow,
        snapshot: &ApplicationSnapshot,
        proof: &HeaderProof,
    ) -> bool {
        view.get_main_content_visible()
            && !self.closing.get()
            && !view.get_closing()
            && !view.get_collection_modal()
            && !view.get_sort_pending()
            && !view.get_collection_busy()
            && matches!(view.get_section(), 0 | 4)
            && ((view.get_section() == 0 && view.get_songs_visible())
                || (view.get_section() == 4 && view.get_detail_available()))
            && self.fields.renewal.borrow().is_none()
            && self.action.borrow().is_none()
            && self.staging.borrow().is_none()
            && proof.section == view.get_section()
            && proof.query_generation == snapshot.query_generation
            && self.table.live.get() == Some(proof.scope())
            && self.fields.display.borrow().stamp() == Some(proof.projection())
            && *self.fields.query.borrow() == *proof.query()
            && proof.order()
                == if view.get_section() == 4 {
                    self.detail_order.get()
                } else {
                    MemberOrder::Sorted
                }
            && snapshot.fields.action_proof() == Some(proof.action_document)
            && snapshot.fields.stamp == Some(proof.projection().registry)
            && proof.scope().library_revision == snapshot.database_generation
            && snapshot
                .fields
                .registry
                .as_ref()
                .is_some_and(|r| Arc::ptr_eq(r, proof.registry()))
            && snapshot
                .fields
                .registry_document
                .as_ref()
                .is_some_and(|d| Arc::ptr_eq(d, proof.registry_document()))
    }
    pub(super) fn publish_header(&self, view: &MainWindow, snapshot: &ApplicationSnapshot) {
        let current = self
            .fields
            .header
            .borrow()
            .as_ref()
            .is_some_and(|p| self.header_current(view, snapshot, p));
        if current {
            return;
        }
        self.revoke_header(view);
        if !self.table.selection_ready()
            || !self.table.summary_current.get()
            || self.table_total.get().is_none()
        {
            return;
        }
        let (Some(scope), Some(projection), Some(registry), Some(document)) = (
            self.table.live.get(),
            self.fields.display.borrow().stamp(),
            snapshot.fields.registry.clone(),
            snapshot.fields.registry_document.clone(),
        ) else {
            return;
        };
        let serial = self
            .fields
            .header_serial
            .get()
            .checked_add(1)
            .expect("Header authority exhausted");
        let Some(action_document) = snapshot.fields.action_proof() else {
            return;
        };
        let proof = HeaderProof {
            key: format!("h:{serial}"),
            basis: CellBasis {
                scope,
                projection,
                query: self.fields.query.borrow().clone(),
                order: if view.get_section() == 4 {
                    self.detail_order.get()
                } else {
                    MemberOrder::Sorted
                },
            },
            registry,
            document,
            section: view.get_section(),
            query_generation: snapshot.query_generation,
            action_document,
        };
        if self.header_current(view, snapshot, &proof) {
            self.fields.header_serial.set(serial);
            view.set_table_header_authority(proof.key().into());
            *self.fields.header.borrow_mut() = Some(proof);
        }
    }
    pub(super) fn observe_fields(&self, view: &MainWindow, snapshot: &ApplicationSnapshot) {
        self.table
            .set_document(view, snapshot.fields.action_proof());
        let document = snapshot.fields.action_proof();
        view.set_field_actions_current(document.is_some());
        if self.fields.document_seen.replace(document) != document {
            let serial = self
                .fields
                .document_serial
                .get()
                .checked_add(1)
                .expect("Field action context exhausted");
            self.fields.document_serial.set(serial);
            view.set_field_action_context(format!("document-action:{serial}").into());
            // Document-only action invalidation: no model/scope/view reset.
            self.revoke_header(view);
        }
        if self.fields.search_view.get() != (view.get_section(), view.get_group_tracks()) {
            self.search_navigation(view);
        }
        let pending = self.fields.pending_search.borrow_mut().take();
        if let Some(pending) = pending
            && !self.closing.get()
            && !view.get_closing()
        {
            self.complete_search(view, pending, snapshot);
        }
        let pending_group = self.fields.group_open.borrow_mut().take();
        if let Some(request) = pending_group {
            self.complete_group_open(view, request, snapshot);
        }
        let pending_value = self.fields.value_open.borrow_mut().take();
        if let Some(request) = pending_value {
            self.complete_metadata_value(view, request, snapshot);
        }
        self.service_search_edit(view, snapshot);
        self.project_search(view);
        if !self.fields.enabled.get()
            && snapshot.fields.ready()
            && self
                .app
                .try_command(kouphonic::application::Command::FieldFrontend)
                .is_ok()
        {
            self.fields.enabled.set(true);
            view.set_field_table_mode(true);
            self.songs.clear_pages();
            self.detail_model.clear_pages();
        }
        if !self.fields.enabled.get() {
            return;
        }
        view.set_fields_available(snapshot.fields.ready());
        let invalid_renewal = self.fields.renewal.borrow().as_ref().is_some_and(|r| {
            self.closing.get()
                || self.section.get() != r.section
                || view.get_section() != r.section
                || snapshot.database_generation != r.scope.library_revision
                || snapshot.query_generation != r.query_generation
                || *self.fields.query.borrow() != r.query
                || (if view.get_section() == 4 {
                    self.detail_order.get()
                } else {
                    MemberOrder::Sorted
                }) != r.order
                || !matches!(
                    snapshot.fields.phase,
                    kouphonic::application::FieldApplyPhase::Applying
                        | kouphonic::application::FieldApplyPhase::Ready
                )
                || snapshot.metadata.saved.registry().map_or(true, |saved| {
                    saved != *r.registry && saved != *r.proof.old_registry().as_ref()
                })
                || snapshot.metadata.save_request > r.proof.request_id
                || (snapshot.metadata.save_request == r.proof.request_id
                    && !snapshot.metadata.save_pending
                    && !snapshot.metadata.save_uncertain
                    && !snapshot.metadata.save_readback_pending
                    && (!snapshot.metadata.save_durable
                        || Arc::ptr_eq(&snapshot.metadata.saved, &r.proof.baseline)))
        });
        if invalid_renewal {
            self.discard_width_renewal(view);
        }
        if self.fields.stamp.get() != snapshot.fields.stamp {
            TableBinding::retire_before(view);
            view.invoke_retire_table_keyboard();
            if self.fields.renewal.borrow().is_none() {
                self.table.leave(view);
                self.scope_spec.borrow_mut().take();
            }
            let retained = self
                .fields
                .renewal
                .borrow()
                .as_ref()
                .is_some_and(|r| r.held.is_some());
            if !retained {
                self.retire_field_rows(view);
                self.fields.display.borrow_mut().clear();
                view.set_field_columns(ModelRc::default());
                self.fields.columns.replace(ModelRc::default());
            }
            self.fields.stamp.set(snapshot.fields.stamp);
            *self.fields.registry.borrow_mut() = snapshot.fields.registry.clone();
            if let Some(registry) = &snapshot.fields.registry {
                let saved = search_fields(view);
                let selected = saved.active(registry);
                if selected != saved {
                    project_search_fields(view, selected);
                }
                let songs = self.fields.songs_query.borrow().clone();
                let songs = if songs.field().is_some_and(|id| registry.field(id).is_none()) {
                    songs.with_field_order(FieldId::TITLE, songs.direction())
                } else {
                    songs
                };
                *self.fields.songs_query.borrow_mut() = songs.with_search_fields(selected);
                if self
                    .fields
                    .field
                    .get()
                    .is_some_and(|id| !registry.field(id).is_some_and(|field| field.sidebar))
                {
                    self.fields.field.set(None);
                    let old = self.fields.query.borrow().clone();
                    *self.fields.query.borrow_mut() =
                        Query::for_field(old.search(), FieldId::TITLE, old.direction())
                            .unwrap()
                            .with_search_fields(selected);
                    let grouped = view.get_section() == 5
                        || (view.get_section() == 0 && view.get_group_tracks());
                    view.set_group_tracks(false);
                    if grouped {
                        view.invoke_navigate(0);
                    }
                }
                match field_table::columns(registry, &self.fields.budget) {
                    Ok(columns) => {
                        view.set_field_columns(columns.clone());
                        self.fields.columns.replace(columns);
                    }
                    Err(e) => self.error(e),
                }
                if self
                    .fields
                    .query
                    .borrow()
                    .field()
                    .is_some_and(|id| registry.field(id).is_none())
                {
                    let old = self.fields.query.borrow().clone();
                    *self.fields.query.borrow_mut() =
                        old.with_field_order(FieldId::TITLE, old.direction());
                }
                if selected != saved {
                    let query = self.fields.query.borrow().clone().with_search_fields(selected);
                    *self.fields.query.borrow_mut() = query;
                }
            }
            self.retire_group_browser(view);
            self.fields.rail_key.borrow_mut().clear();
        }
        if !snapshot.fields.ready() {
            view.set_group_error(snapshot.fields.message.as_ref().into());
            return;
        }
        let registry_to_rebind = self
            .fields
            .renewal
            .borrow()
            .as_ref()
            .filter(|r| {
                !r.submitted
                    && snapshot.fields.registry.as_deref() == Some(r.registry.as_ref())
                    && snapshot.metadata.save_request == r.proof.request_id
                    && !snapshot.metadata.save_pending
                    && !snapshot.metadata.save_uncertain
                    && !snapshot.metadata.save_readback_pending
                    && snapshot.metadata.save_durable
                    && !Arc::ptr_eq(&snapshot.metadata.saved, &r.proof.baseline)
                    && snapshot.metadata.saved.registry().ok().as_ref() == Some(r.registry.as_ref())
            })
            .map(|r| r.registry.clone());
        if let Some(registry) = registry_to_rebind {
            let epoch = self.bump();
            let request = self
                .table
                .actions
                .borrow_mut()
                .rebind_presentation(registry, epoch);
            match request {
                Ok(request) => {
                    self.fields.renewal.borrow_mut().as_mut().unwrap().request =
                        Some((request.0, epoch));
                    self.table.queue(request, snapshot.fields.action_proof());
                    self.fields.renewal.borrow_mut().as_mut().unwrap().submitted = true;
                }
                Err(_) => {
                    self.discard_width_renewal(view);
                }
            }
        }
        let key = format!(
            "{}:{}:{:?}",
            snapshot.fields.stamp.unwrap().incarnation,
            snapshot.database_generation,
            self.fields.field.get()
        );
        if *self.fields.rail_key.borrow() != key {
            if let Some(registry) = &snapshot.fields.registry {
                match field_groups_ui::field_rail(
                    registry,
                    self.fields.field.get(),
                    &self.fields.budget,
                ) {
                    Ok(rows) => {
                        view.set_sidebar_labels(
                            std::iter::once("Songs\nPlaylists\nSettings\nExit".to_owned())
                                .chain(rows.iter().map(|r| r.label.to_string()))
                                .collect::<Vec<_>>()
                                .join("\n")
                                .into(),
                        );
                        view.set_group_fields(rows);
                    }
                    Err(e) => self.error(e),
                }
            }
            *self.fields.rail_key.borrow_mut() = key;
            if view.get_section() == 5 && self.fields.field.get().is_some() {
                self.request_group_catalog(view, None);
            } else if let Some(stamp) = snapshot.fields.stamp {
                view.set_group_scope(
                    format!(
                        "rail:{}:{}",
                        stamp.incarnation, snapshot.database_generation
                    )
                    .into(),
                );
                view.set_group_display(format!("rail:{}", stamp.presentation_revision).into());
            }
        }
        if view.get_section() == 5
            && view.get_main_content_visible()
            && self.fields.catalog_deferred.get()
        {
            self.request_group_catalog(view, self.fields.catalog_after.get());
        }
    }
    pub(super) fn bind_field_display(
        &self,
        view: &MainWindow,
        scope: s::ScopeStamp,
    ) -> Result<(), String> {
        self.retire_field_rows(view);
        let registry = self.fields.registry.borrow();
        let registry = registry.as_ref().ok_or("Field registry unavailable")?;
        let stamp = self
            .fields
            .stamp
            .get()
            .ok_or("Field registry stamp unavailable")?;
        self.fields.display.borrow_mut().bind(
            scope,
            stamp,
            registry,
            if scope.collection.is_some() {
                self.detail_order.get()
            } else {
                MemberOrder::Sorted
            },
        )?;
        self.fields.last_revision.set(0);
        self.accept_track_content(scope);
        Ok(())
    }
    pub(super) fn accept_field_reply(
        &self,
        _view: &MainWindow,
        local: u64,
        reply: DynamicReply,
    ) -> Result<(), String> {
        let page = reply.into_field_page()?;
        self.fields.display.borrow_mut().accept_owned_page(local, page)
    }
    pub(super) fn retire_field_rows(&self, view: &MainWindow) {
        self.revoke_header(view);
        TableBinding::retire_before(view);
        self.art.borrow_mut().retire_presentation(view, &self.table);
        self.fields.rows.retire();
        view.set_track_content_state(super::super::TrackContentState::Pending);
        self.fields.pages.replace([None, None]);
        view.set_field_data(ModelRc::from(self.fields.rows.clone()));
        view.set_rows(self.fields.rows.list_model());
        view.set_detail_model(self.fields.rows.list_model());
        self.visible_key.borrow_mut().clear();
    }
    pub(super) fn retire_fields(&self, view: &MainWindow) {
        self.fields.value_open.borrow_mut().take();
        self.discard_width_renewal(view);
        self.revoke_header(view);
        self.retire_field_rows(view);
        self.fields.display.borrow_mut().clear();
        self.retire_group_browser(view);
    }
    pub(super) fn publish_fields(&self, view: &MainWindow, snapshot: &ApplicationSnapshot) {
        if self.fields.renewal.borrow().is_some() {
            return;
        }
        // Hidden startup may prepare the first frame. After the first reveal,
        // tray hide/minimize releases rich table copies without leaving the SQL
        // selection scope or changing the scalar extent/focus/scroll properties.
        let visible = view.window().is_visible();
        if visible {
            self.fields.window_seen.set(true);
        }
        let inactive = self.fields.window_seen.get()
            && (!visible || kouphonic::window::is_minimized(view.window()));
        if inactive
            && !focused_delegate_requires_projection(view)
            && self.fields.display.borrow_mut().suspend_projection()
        {
            TableBinding::retire_before(view);
            self.fields.rows.suspend_payload();
            self.fields.pages.replace([None, None]);
            return;
        }
        if !inactive {
            self.fields.display.borrow_mut().resume_projection();
        }
        // Destination ownership survives lyrics covering the main card.
        // Only exposed geometry below may request new projection work.
        let destination_active = matches!(view.get_section(), 0 | 4);
        if !destination_active || !snapshot.fields.ready() {
            if self.fields.rows.row_count() > 0 {
                self.retire_field_rows(view);
                self.fields.display.borrow_mut().clear();
            }
            if view.get_section() != 5 && self.fields.catalog.get().is_some() {
                self.retire_group_browser(view);
            }
            return;
        }
        // Geometry suppresses new demand only. Keep the existing bounded rows,
        // source proof and in-flight owners until their normal retirement fences.
        if !view.get_track_viewport_active() {
            return;
        }
        // A scope replacement retires its projection before requesting the
        // reply. Never publish retained rows while that reply is still pending.
        let Some(scope) = self.table.live.get() else {
            return;
        };
        let expected = snapshot.fields.stamp.map(|registry| {
            kouphonic::library_fields::projection::ProjectionStamp {
                registry,
                database_revision: scope.library_revision,
                scope_revision: scope.library_revision,
                scope_id: scope.token.table_scope(),
                display_generation: scope.token.display_epoch(),
            }
        });
        if self.fields.display.borrow().stamp() != expected {
            self.error("The field projection no longer matches its current scope.");
            self.retire_field_rows(view);
            self.fields.display.borrow_mut().clear();
            self.table.leave(view);
            self.scope_spec.borrow_mut().take();
            return;
        }
        let detail = view.get_section() == 4;
        let height = if detail {
            view.get_detail_row_height()
        } else {
            view.get_song_row_height()
        }
        .max(28.0);
        let first = if detail {
            view.get_detail_first_row().max(0) as u64
        } else {
            ((-view.get_song_scroll_y()).max(0.0) / height).floor() as u64
        };
        let visible = if detail {
            view.get_detail_visible_count().max(0) as usize
        } else {
            (view.get_song_visible_height() / height).ceil() as usize + 1
        }
        .min(240);
        if let Err(e) = self.fields.display.borrow_mut().viewport(first, visible) {
            self.error(e)
        }
        let (stamp, total, targets, revision, pages) = {
            let mut d = self.fields.display.borrow_mut();
            (
                d.stamp(),
                d.count.unwrap_or(0),
                d.targets(),
                d.revision,
                std::mem::take(&mut d.pages),
            )
        };
        let Some(stamp) = stamp else { return };
        let mut held = self.fields.pages.borrow_mut();
        let prior = held.clone();
        let next = std::array::from_fn(|i| {
            prior
                .iter()
                .flatten()
                .find(|p| p.logical_start == targets[i])
                .cloned()
        });
        let mut changed = held.iter().zip(&next).any(|(a, b)| {
            a.as_ref().map(|p| p.logical_start) != b.as_ref().map(|p| p.logical_start)
        });
        *held = next;
        for page in pages {
            if page.stamp() != stamp || !targets.contains(&page.start()) {
                continue;
            }
            match ProjectedPage::new(&page, page.start(), &self.fields.budget) {
                Ok(projected) => {
                    let index = usize::from(projected.logical_start != targets[0]);
                    held[index] = Some(projected);
                    changed = true;
                }
                Err(e) => {
                    if e == "All four library page reservations are still owned." {
                        self.fields.display.borrow_mut().pages.push(page);
                    } else {
                        self.fields.display.borrow_mut().error = Some(e.clone());
                        self.error(e);
                    }
                }
            }
        }
        if changed || self.fields.last_revision.replace(revision) != revision {
            TableBinding::retire_before(view);
            let next = held.clone();
            drop(held);
            if let Err(e) = self.fields.rows.replace_compatible(
                stamp,
                total.min(i32::MAX as u64) as usize,
                next,
            ) {
                self.error(e)
            }
            self.summary_dirty.set(true);
        } else {
            drop(held);
        }
        view.set_field_sort_token(
            if detail && self.detail_order.get() == MemberOrder::Stored {
                "".into()
            } else {
                self.fields
                    .query
                    .borrow()
                    .field()
                    .unwrap_or(FieldId::TITLE)
                    .get()
                    .to_string()
                    .into()
            },
        );
        view.set_sort_descending(self.fields.query.borrow().direction() == Direction::Descending);
        view.set_detail_sort_descending(
            self.fields.query.borrow().direction() == Direction::Descending,
        );
        let key = (0..visible)
            .filter_map(|slot| {
                self.fields
                    .rows
                    .handle(first + slot as u64)
                    .map(|h| (h.logical_index as usize, h.track))
            })
            .collect::<Vec<_>>();
        let visible_changed = *self.visible_key.borrow() != key;
        if visible_changed {
            let old = self.table.visible.borrow();
            let known_zero = self.checked.get() == 0 && self.table.summary_current.get();
            let rows = key
                .iter()
                .map(|(index, track)| Visible {
                    index: *index,
                    track: *track,
                    checked: old
                        .iter()
                        .find(|r| r.track == *track)
                        .and_then(|r| r.checked)
                        .or_else(|| known_zero.then_some(false)),
                })
                .collect::<Vec<_>>();
            drop(old);
            let basis = CellBasis {
                scope,
                projection: stamp,
                query: self.fields.query.borrow().clone(),
                order: if detail {
                    self.detail_order.get()
                } else {
                    MemberOrder::Sorted
                },
            };
            if let Err(e) =
                self.table
                    .publish_visible_compatible(view, total as usize, &rows, &basis)
            {
                self.error(e);
                return;
            }
            *self.visible_key.borrow_mut() = key;
        }
        let physical = (if detail {
            view.get_detail_row_height()
        } else {
            view.get_song_row_height()
        } * view.window().scale_factor())
        .ceil()
        .max(1.0) as u32;
        if visible_changed || self.artwork_edge.get() != physical {
            match self.art.borrow_mut().demand(view, &self.table, physical) {
                Ok(()) => self.artwork_edge.set(physical),
                Err(error) => self.error(error),
            }
        }
        let index = |id: Option<TrackId>| -> i32 {
            self.fields
                .pages
                .borrow()
                .iter()
                .flatten()
                .find_map(|page| {
                    (0..page.len()).find_map(|n| {
                        self.fields
                            .rows
                            .handle(page.logical_start + n as u64)
                            .filter(|h| Some(h.track) == id)
                            .map(|h| h.logical_index as i32)
                    })
                })
                .unwrap_or(-1)
        };
        view.set_playing_index(index(snapshot.playing));
        view.set_detail_playing(index(snapshot.playing));
        let selected = index(snapshot.selected);
        if selected >= 0 {
            if detail {
                view.set_detail_selected(selected);
            } else {
                view.set_selected_index(selected);
            }
            if let Some(row) = self.fields.rows.row_data(selected as usize)
                && let Some(title) = row.values.row_data(0)
            {
                view.set_selected_label(format!("Selected: {title}").into());
            }
        }
        view.set_page_label(format!("{total} songs").into());
        if let Some(error) = &self.fields.display.borrow().error {
            self.observe_error(ErrorOwner::Dense, Some(error.clone()));
        }
    }
    fn request_group_catalog(&self, view: &MainWindow, after: Option<GroupId>) {
        if !view.get_main_content_visible() {
            self.retire_group_browser(view);
            self.fields.catalog_after.set(after);
            self.fields.catalog_deferred.set(true);
            return;
        }
        self.fields.catalog_deferred.set(false);
        let Some(proof) = self.field_document() else {
            // Keep the already displayed page while its document gate is closed.
            return;
        };
        self.fields.catalog_after.set(after);
        if !self.groups.borrow_mut().catalog_may_start() {
            self.project_group_check_state(view);
            return;
        }
        self.groups.borrow_mut().page_loading();
        self.project_group_check_state(view);
        let Some(field) = self.fields.field.get() else {
            return;
        };
        let Some(registry) = self.fields.stamp.get() else {
            return;
        };
        let Some(request) = self.fields.serial.get().checked_add(1) else {
            self.error("Group request identity exhausted");
            return;
        };
        self.fields.serial.set(request);
        let stamp = CatalogStamp {
            registry,
            database_revision: self
                .app
                .snapshot()
                .map_or(self.library_revision.get(), |s| s.database_generation),
            field,
            request,
            display_generation: self.bump(),
        };
        if let Err(e) = self.fields.browser.borrow_mut().expect(stamp) {
            self.error(e);
            return;
        }
        self.fields.catalog.set(Some(stamp));
        self.fields.catalog_proof.set(Some(proof));
        self.fields.catalog_after.set(after);
        self.fields.catalog_wanted.set(true);
        self.project_group_browser(view);
        // A different field/library/registry detaches its old model before
        // hydration. Slint's remaining model references retain the old charge.
        drop(self.fields.browser.borrow_mut().take_retired_rows());
    }
    pub(super) fn request_current_group_checks_page(&self, view: &MainWindow) {
        self.request_group_catalog(view, self.fields.catalog_after.get());
    }
    pub(super) fn group_catalog_current(&self, view: &MainWindow, stamp: CatalogStamp) -> bool {
        !self.closing.get()
            && !view.get_closing()
            && view.get_section() == 5
            && self.fields.field.get() == Some(stamp.field)
            && self.fields.catalog.get() == Some(stamp)
    }
    pub(super) fn dispose_group_catalog(&self, view: &MainWindow, stamp: CatalogStamp) {
        if !self.group_catalog_current(view, stamp) {
            return;
        }
        // Dispose only this exact frontend demand. The original request/reply
        // keeps its normal owner; current observation may mint a newer demand.
        self.fields.catalog_wanted.set(false);
        self.fields.catalog.set(None);
        self.fields.browser.borrow_mut().revoke_demand();
        self.project_group_browser(view);
    }
    #[cfg(test)]
    pub(super) fn accept_group_reply(
        &self,
        view: &MainWindow,
        stamp: CatalogStamp,
        reply: &DynamicReply,
    ) -> Result<(), String> {
        let snapshot = self.app.snapshot();
        self.accept_group_reply_snapshot(view, stamp, reply, snapshot.as_ref())
    }
    pub(super) fn accept_group_reply_snapshot(
        &self,
        view: &MainWindow,
        stamp: CatalogStamp,
        reply: &DynamicReply,
        snapshot: Option<&ApplicationSnapshot>,
    ) -> Result<(), String> {
        if !self.group_catalog_current(view, stamp) {
            return Ok(());
        }
        let snapshot =
            snapshot.ok_or("Original catalog completion is awaiting a presentation snapshot")?;
        if !snapshot.fields.ready()
            || snapshot.fields.stamp != Some(stamp.registry)
            || snapshot.database_generation != stamp.database_revision
        {
            self.dispose_group_catalog(view, stamp);
            return Ok(());
        }
        let w::Response::Groups(groups) = reply.result().map_err(|e| e.to_string())? else {
            return Err("Unexpected group catalog reply".into());
        };
        let page = groups.view();
        if page.registry() != stamp.registry
            || page.field() != stamp.field
            || page.library_revision() != stamp.database_revision
        {
            return Err("Group catalog stamp differs".into());
        }
        let items = page
            .rows()
            .iter()
            .map(|r| CatalogItem {
                id: r.id(),
                missing: r.missing(),
                label: r.label(),
                tracks: r.track_count(),
            })
            .collect::<Vec<_>>();
        let published = self.fields.browser.borrow_mut().publish(
            stamp,
            &items,
            None,
            page.next_after(),
            &self.fields.budget,
        )?;
        if !published {
            // A duplicate/obsolete reply cannot install its receipt underneath
            // a different accepted catalog, even when its rows were rejected.
            return Ok(());
        }
        self.groups
            .borrow_mut()
            .page(groups.receipt(), stamp.request, stamp.display_generation);
        self.project_group_browser(view);
        #[cfg(feature = "row-input-diagnostics")]
        nt::record(nt::Kind::GroupPublished,0,[stamp.request,stamp.display_generation,stamp.field.get() as u64,view.get_group_values().row_count() as u64]);
        self.fields.browser.borrow_mut().take_retired_rows();
        Ok(())
    }
    pub(super) fn project_group_browser(&self, view: &MainWindow) {
        let b = self.fields.browser.borrow();
        view.set_group_values(b.rows.clone());
        view.set_group_loading(b.loading);
        view.set_group_error(b.error.as_str().into());
        view.set_group_has_more(b.next_after.is_some());
        if let Some(stamp) = self.fields.catalog.get() {
            view.set_group_scope(stamp.scope_key().into());
            view.set_group_display(stamp.display_key().into());
            view.set_group_field_token(stamp.field.get().to_string().into());
            let name = self
                .fields
                .registry
                .borrow()
                .as_ref()
                .and_then(|r| r.field(stamp.field))
                .map(|f| f.name.clone())
                .unwrap_or_default();
            view.set_group_field_label(name.into());
        }
    }
    fn retire_group_browser(&self, view: &MainWindow) {
        self.fields.catalog_deferred.set(false);
        if self.closing.get() || view.get_closing() {
            self.groups.borrow_mut().leave();
        } else {
            self.groups.borrow_mut().suspend_view();
        }
        view.set_group_values(ModelRc::default());
        let _retired = self.fields.browser.borrow_mut().retire();
        self.fields.catalog.set(None);
        self.fields.catalog_wanted.set(false);
    }
    fn metadata_value_origin(
        &self,
        view: &MainWindow,
        intent: &super::super::ValueIntent,
    ) -> Option<ValueOrigin> {
        if self.closing.get()
            || !view.get_ready()
            || view.get_closing()
            || view.get_table_modal_blocked()
            || !(0..128).contains(&intent.ordinal)
        {
            return None;
        }
        if intent.row < 0 {
            return ((intent.row == -2 || view.get_metadata_card_visible())
                && view.window().is_visible()
                && !kouphonic::window::is_minimized(view.window())
                && view.get_information_visit() != i32::MAX
                && intent.display == view.get_information_token())
                .then_some(ValueOrigin::Information);
        }
        if intent.scope != view.get_table_scope()
            || intent.display != view.get_table_display()
            || !view.get_track_viewport_active()
        {
            return None;
        }
        self.fields.rows.handle(intent.row as u64).map(ValueOrigin::Track)
    }
    fn open_metadata_value(&self, intent: super::super::ValueIntent) {
        let Some(view) = self.view.upgrade() else { return };
        let Some(origin) = self.metadata_value_origin(&view, &intent) else { return };
        let Some(proof) = self.field_document() else { return };
        let Ok(field) = super::super::field_settings::parse_id(&intent.field) else { return };
        if field == FieldId::TITLE {
            return;
        }
        let request = ValueOpen {
            intent,
            origin,
            field,
            proof,
            visit: self.keyboard_navigation.get(),
        };
        self.fields.value_open.borrow_mut().take();
        if let Some(snapshot) = self.app.snapshot() {
            self.complete_metadata_value(&view, request, &snapshot);
        } else {
            // Only the latest click may wait for publication. It owns no SQL reply or page.
            *self.fields.value_open.borrow_mut() = Some(request);
        }
    }
    fn complete_metadata_value(
        &self,
        view: &MainWindow,
        request: ValueOpen,
        snapshot: &ApplicationSnapshot,
    ) {
        let ValueOpen { intent, origin, field, proof, visit } = request;
        if self.keyboard_navigation.get() != visit
            || self.field_document() != Some(proof)
            || snapshot.fields.action_proof() != Some(proof)
            || self.metadata_value_origin(view, &intent) != Some(origin)
        {
            return;
        }
        let Some(registry) = snapshot.fields.stamp else { return };
        let Some(fields) = snapshot.fields.registry.as_ref() else { return };
        if !fields.field(field).is_some_and(|f| f.sidebar) {
            return;
        }
        let ordinal = intent.ordinal as u32;
        let (track, projection, target_incarnation, information_revision) = match origin {
            ValueOrigin::Track(handle) => {
                if handle.stamp.registry != registry
                    || handle.stamp.database_revision != snapshot.database_generation
                {
                    return;
                }
                (handle.track, Some(handle.stamp), None, None)
            }
            ValueOrigin::Information => {
                let visit = view.get_information_visit();
                let Some(info) = super::super::information_ui::current(snapshot) else { return };
                let Some(target) = snapshot.artwork_target.as_ref() else { return };
                if (intent.row == -2 && fields.roles.artist != Some(field))
                    || !info.values.iter().any(|v| v.field == field && v.ordinal == ordinal)
                    || intent.display.as_str() != super::super::information_ui::token(snapshot, visit)
                    || intent.scope.as_str() != super::super::information_ui::content_token(snapshot, visit)
                {
                    return;
                }
                (info.track, None, Some(target.incarnation), Some((info.revision, visit)))
            }
        };
        let visit = ValueVisit {
            track, field, ordinal, database: snapshot.database_generation, registry, proof, visit,
            information: origin == ValueOrigin::Information,
            row: intent.row, projection, target_incarnation, information_revision,
        };
        if !self.enqueue_proved(
            Client::Catalog,
            Route::ValueGroup(visit),
            w::Request::ValueGroup { track, field, ordinal, database: visit.database },
            Some(proof),
        ) {
            self.error("Category navigation is busy. Try the value again.");
        }
    }
    pub(super) fn accept_value_group(&self,view:&MainWindow,visit:ValueVisit,group:Option<u64>,snapshot:Option<&ApplicationSnapshot>) {
        let Some(snapshot)=snapshot else{return};
        if self.closing.get() || !view.get_ready() || view.get_closing() || view.get_table_modal_blocked() || self.keyboard_navigation.get()!=visit.visit || self.field_document()!=Some(visit.proof) || snapshot.fields.action_proof()!=Some(visit.proof) || snapshot.fields.stamp!=Some(visit.registry) || snapshot.database_generation!=visit.database {return;}
        if !snapshot.fields.registry.as_ref().is_some_and(|r|r.field(visit.field).is_some_and(|f|f.sidebar)) {return;}
        if visit.information {
            if visit.row == -2 && !snapshot.fields.registry.as_ref().is_some_and(|r|r.roles.artist==Some(visit.field)) {return;}
            if (visit.row != -2 && !view.get_metadata_card_visible()) || !view.window().is_visible() || kouphonic::window::is_minimized(view.window())
                || snapshot.artwork_target.as_ref().map(|t|t.incarnation)!=visit.target_incarnation
                || !super::super::information_ui::current(snapshot).is_some_and(|i|
                    i.track==visit.track && i.database==visit.database
                    && visit.information_revision==Some((i.revision,view.get_information_visit()))
                    && i.values.iter().any(|value|value.field==visit.field && value.ordinal==visit.ordinal)) {return;}
        }else if !self.table.visible.borrow().iter().any(|r|r.index==visit.row as usize && r.track==visit.track) || self.fields.rows.handle(visit.row as u64).is_none_or(|h|h.track!=visit.track || Some(h.stamp)!=visit.projection) {return;}
        let Some(group)=group.and_then(|n|i64::try_from(n).ok()).and_then(|n|GroupId::new(n).ok()) else {self.error("This metadata value is no longer available. Try its current value again.");return};
        *self.fields.query.borrow_mut()=Query::for_field("",FieldId::TITLE,Direction::Ascending).unwrap().in_group(group);
        self.fields.field.set(Some(visit.field));
        self.field_scope_intent(Some(visit.proof));
        self.fields.search_text.borrow_mut().clear();
        view.set_group_field_token(visit.field.get().to_string().into());
        if let Some(field)=snapshot.fields.registry.as_ref().and_then(|r|r.field(visit.field)) {view.set_group_field_label(field.name.as_str().into());}
        view.set_group_tracks(true);
        self.fields.entering_group.set(true);
        view.invoke_navigate(0);
        self.scope_spec.borrow_mut().take();self.table.leave(view);self.retire_field_rows(view);
    }
    fn open_group(
        &self,
        token: SharedString,
        scope: SharedString,
        display: SharedString,
    ) {
        let Some(view) = self.view.upgrade() else {
            return;
        };
        if view.get_section() != 5 || view.get_closing() || view.get_table_modal_blocked() {
            return;
        }
        let Some(document) = self.field_document() else { return };
        let request = GroupOpen {
            token,
            scope,
            display,
            document,
            visit: self.keyboard_navigation.get(),
        };
        self.fields.group_open.borrow_mut().take();
        if let Some(snapshot) = self.app.snapshot() {
            self.complete_group_open(&view, request, &snapshot);
        } else {
            // Publication may hold the snapshot for this callback. Retain
            // only the clicked row authority until the next observation.
            *self.fields.group_open.borrow_mut() = Some(request);
        }
    }
    fn complete_group_open(
        &self,
        view: &MainWindow,
        request: GroupOpen,
        snapshot: &ApplicationSnapshot,
    ) {
        if self.closing.get()
            || view.get_section() != 5
            || view.get_closing()
            || view.get_table_modal_blocked()
            || self.keyboard_navigation.get() != request.visit
        {
            return;
        }
        let result = {
            let browser = self.fields.browser.borrow();
            browser
                .capture(&request.token, &request.scope, &request.display)
                .and_then(|h| browser.tracks_query(h).map(|q| (h, q)))
        };
        match result {
            Ok((handle, query)) => {
                let document = request.document;
                if self.field_document() != Some(document)
                    || snapshot.fields.action_proof() != Some(document)
                    || snapshot.fields.stamp != Some(handle.stamp.registry)
                    || snapshot.database_generation != handle.stamp.database_revision
                {
                    self.error("The group changed. Open its current value list again.");
                    return;
                }
                self.field_scope_intent(Some(document));
                *self.fields.search_text.borrow_mut() = query.search().to_owned();
                *self.fields.query.borrow_mut() = query;
                view.set_group_tracks(true);
                self.fields.entering_group.set(true);
                view.invoke_navigate(0);
                self.scope_spec.borrow_mut().take();
                self.table.leave(view);
                self.retire_field_rows(view);
            }
            Err(e) => self.error(e),
        }
    }
}

#[cfg(test)]
#[path = "../../dev/tests/final_fields_root.rs"]
mod tests;
