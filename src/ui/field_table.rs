// GPL-3.0-only. Bounded Slint projection only; no SQL, files or command consumer.
#[cfg(test)]
use super::SongCell;
use super::{FieldCell, FieldTableColumn, FieldTableRow};
use kouphonic::{
    library_fields::{FieldId, FieldRegistry, MAX_FIELDS, projection::ProjectionStamp},
    page::{
        FieldColumns, FieldPage, FieldUiBudget, FieldUiLease, FieldWindow, UI_FIELD_PAGE_BYTES,
    },
    query::{Direction, Query, TrackId},
};
use slint::{Model, ModelNotify, ModelRc, SharedString};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};

#[cfg(test)]
mod information_projection_tests {
    use super::*;
    #[test]
    fn information_review_value_boundaries_and_nested_retirement_admission() {
        let mut registry=FieldRegistry::default();registry.fields.iter_mut().find(|f|f.id==FieldId::COMPOSER).unwrap().songs=true;
        let columns=FieldColumns::from_registry(&registry).unwrap();
        let values=columns.fields().map(|id|if id==FieldId::COMPOSER {"Literal; name\0Second value"}else{"Title"}).collect::<Vec<_>>();
        let backend=kouphonic::page::PageBudget::new();let mut builder=backend.reserve_fields(columns).unwrap();
        builder.push(TrackId::new(1).unwrap(),0,false,&values).unwrap();
        let stamp=ProjectionStamp{registry:kouphonic::library_fields::projection::RegistryStamp{incarnation:1,presentation_revision:1,extraction_revision:1},database_revision:1,scope_id:1,scope_revision:1,display_generation:1};
        let page=builder.finish(stamp,0,1,None);let budget=FieldUiBudget::default();let projected=ProjectedPage::new(&page,0,&budget).unwrap();
        assert_eq!(projected.rows[0].data.values.row_data(4).unwrap(),"Literal; name, Second value");
        let held=projected.rows[0].data.segments.row_data(4).unwrap().values;
        assert_eq!(held.row_count(),2);assert_eq!(held.row_data(0).unwrap(),"Literal; name");assert_eq!(held.row_data(1).unwrap(),"Second value");
        drop(page);drop(projected);assert_eq!(budget.used_bytes(),UI_FIELD_PAGE_BYTES);
        drop(held);assert_eq!(budget.used_bytes(),0);
    }
    fn ellipsis_review_page() -> (FieldRegistry, Arc<FieldPage>) {
        let registry=FieldRegistry::default();let columns=FieldColumns::from_registry(&registry).unwrap();
        let marker_only=format!("{}\0hidden", "a".repeat(188));
        let partial="é".repeat(100);
        let backend=kouphonic::page::PageBudget::new();let mut builder=backend.reserve_fields(columns.clone()).unwrap();
        for (rank,artist) in ["First\0…", marker_only.as_str(), "…", partial.as_str()].into_iter().enumerate() {
            let values=columns.fields().map(|field|if field==FieldId::ARTIST {artist}else{"Value"}).collect::<Vec<_>>();
            builder.push(TrackId::new(rank as i64+1).unwrap(),rank as u64,false,&values).unwrap();
        }
        let stamp=ProjectionStamp{registry:kouphonic::library_fields::projection::RegistryStamp{incarnation:1,presentation_revision:1,extraction_revision:1},database_revision:1,scope_id:1,scope_revision:1,display_generation:1};
        (registry,builder.finish(stamp,0,4,None))
    }
    #[test]
    fn ellipsis_review_explicit_marker_survives_page_reassembly_and_projection() {
        let (_,page)=ellipsis_review_page();
        assert_eq!(page.cell_marker(0,1),None);assert_eq!(page.cell_marker(1,1),Some(189));
        assert_eq!(page.cell_marker(2,1),None);assert_eq!(page.cell_marker(3,1),Some(188));
        let backend=kouphonic::page::PageBudget::new();let mut copy=backend.reserve_fields(page.columns().clone()).unwrap();
        for (index,row) in page.rows().iter().enumerate() {
            let values=(0..page.columns().len()).map(|column|page.cell(index,column).unwrap()).collect::<Vec<_>>();
            let markers=(0..page.columns().len()).map(|column|page.cell_marker(index,column)).collect::<Vec<_>>();
            copy.push_display(row.id(),row.rank(),row.checked(),&values,&markers).unwrap();
        }
        let copy=copy.finish(page.stamp(),0,4,None);let budget=FieldUiBudget::default();
        let projection=ProjectedPage::new(&copy,0,&budget).unwrap();
        for row in 0..4 { assert_eq!(copy.cell_marker(row,1),page.cell_marker(row,1)); }
        let cell=|row:usize|projection.rows[row].data.segments.row_data(1).unwrap();
        assert_eq!(cell(0).values.row_data(1).unwrap(),"…");assert!(!cell(0).trailing_marker);
        assert_eq!(cell(1).values.row_data(1).unwrap(),"…");assert!(cell(1).trailing_marker);
        assert_eq!(cell(2).values.row_data(0).unwrap(),"…");assert!(!cell(2).trailing_marker);
        assert!(!cell(3).trailing_marker,"A real value's truncated prefix keeps its ordinal link");
    }
    library_fixture_tests! {
        #[test]
        fn ellipsis_review_literal_values_activate_original_field_ordinals() {
            std::thread::Builder::new().stack_size(env!("KOUPHONIC_MAIN_STACK_RESERVE_BYTES").parse().unwrap())
                .spawn(|| {
                    use slint::{ComponentHandle, VecModel};
                    use slint::private_unstable_api::re_exports::{AccessibleStringProperty, AccessibilityAction, ItemRc, WindowInner};
                    let view=super::super::tests::isolated_component();
                    let (registry,page)=ellipsis_review_page();let budget=FieldUiBudget::default();
                    let projected=ProjectedPage::new(&page,0,&budget).unwrap();
                    view.set_ready(true);view.set_fields_available(true);view.set_field_table_mode(true);
                    view.set_table_scope("ellipsis-scope".into());view.set_table_display("ellipsis-display".into());
                    view.set_field_columns(columns(&registry,&budget).unwrap());
                    view.set_rows(ModelRc::new(VecModel::from(vec![slint::StandardListViewItem::from("Value");4])));
                    view.set_song_cells(ModelRc::new(VecModel::from((0..4).map(|i|SongCell {identity:format!("t:{}",i+1).into(),ready:true,..Default::default()}).collect::<Vec<_>>())));
                    view.set_field_data(ModelRc::new(VecModel::from(projected.rows.iter().map(|r|r.data.clone()).collect::<Vec<_>>())));
                    let clicks=Rc::new(RefCell::new(Vec::new()));let sink=clicks.clone();
                    view.on_metadata_value(move|intent|sink.borrow_mut().push((intent.row,intent.field.to_string(),intent.ordinal,intent.scope.to_string(),intent.display.to_string())));
                    view.set_shown_scene(view.get_target_scene());view.window().set_size(slint::LogicalSize::new(1280.,800.));view.show().unwrap();
                    slint::platform::update_timers_and_animations();view.window().take_snapshot().unwrap();
                    let mut pending=vec![ItemRc::new_root(WindowInner::from_pub(view.window()).component())];let mut found=0;
                    while let Some(item)=pending.pop() {
                        if item.is_visible() && item.accessible_string_property(AccessibleStringProperty::Label).as_deref()==Some("…") {
                            found+=1;item.accessible_action(&AccessibilityAction::Default);
                        }
                        let mut child=item.first_child();while let Some(next)=child {child=next.next_sibling();pending.push(next);}
                    }
                    assert!(found>=2,"Find the actual literal-ellipsis controls");
                    let mut actual=clicks.borrow().clone();actual.sort();
                    assert_eq!(actual,[(0,"2".into(),1,"ellipsis-scope".into(),"ellipsis-display".into()),(2,"2".into(),0,"ellipsis-scope".into(),"ellipsis-display".into())]);
                    view.hide().unwrap();
                }).unwrap().join().unwrap();
        }
    }

}
fn invalid(message: &str) -> String {
    message.into()
}

#[cfg(test)]
#[path = "../../dev/tests/render_model_construction.rs"]
mod construction_tests;

struct ColumnModel {
    rows: Vec<FieldTableColumn>,
    _lease: Arc<FieldUiLease>,
    notify: ModelNotify,
}
impl Model for ColumnModel {
    type Data = FieldTableColumn;
    fn row_count(&self) -> usize {
        self.rows.len()
    }
    fn row_data(&self, row: usize) -> Option<Self::Data> {
        self.rows.get(row).cloned()
    }
    fn model_tracker(&self) -> &dyn slint::ModelTracker {
        &self.notify
    }
}
pub fn columns(
    registry: &FieldRegistry,
    budget: &FieldUiBudget,
) -> Result<ModelRc<FieldTableColumn>, String> {
    let order = FieldColumns::from_registry(registry).map_err(|e| e.to_string())?;
    let charge = order.fields().try_fold(4096usize, |bytes, id| {
        let field = registry
            .field(id)
            .ok_or_else(|| invalid("Missing admitted column"))?;
        bytes
            .checked_add(3 * field.name.len() + 32 + std::mem::size_of::<FieldTableColumn>() + 256)
            .ok_or_else(|| invalid("Column capacity overflow"))
    })?;
    let lease = budget.reserve(charge).map_err(|e| e.to_string())?;
    let mut rows = Vec::new();
    rows.try_reserve_exact(order.len())
        .map_err(|_| invalid("Column allocation failed"))?;
    let mut left = 0.0;
    for id in order.fields() {
        let field = registry.field(id).unwrap();
        rows.push(FieldTableColumn {
            token: id.get().to_string().into(),
            label: field.name.as_str().into(),
            left,
            width: field.width as f32,
            linked: field.sidebar && id != FieldId::TITLE,
        });
        left += field.width as f32;
    }
    Ok(ModelRc::new(ColumnModel {
        rows,
        _lease: lease,
        notify: ModelNotify::default(),
    }))
}
// Single values use an inline array; split/flat values retain a bounded Vec.
// Both shapes keep the same original page lease through actual model release.
struct CellModel<V> {
    values: V,
    _lease: Arc<FieldUiLease>,
    notify: ModelNotify,
}
impl<V: AsRef<[SharedString]> + 'static> Model for CellModel<V> {
    type Data = SharedString;
    fn row_count(&self) -> usize {
        self.values.as_ref().len()
    }
    fn row_data(&self, row: usize) -> Option<Self::Data> {
        self.values.as_ref().get(row).cloned()
    }
    fn model_tracker(&self) -> &dyn slint::ModelTracker {
        &self.notify
    }
}
// The extra marker bit fits the existing 33-column descriptor reservation.
const _: () = assert!(std::mem::size_of::<FieldCell>() <= 64);
struct SegmentModel { rows:Vec<FieldCell>, _lease:Arc<FieldUiLease>, notify:ModelNotify }
impl Model for SegmentModel {
    type Data=FieldCell;
    fn row_count(&self)->usize { self.rows.len() }
    fn row_data(&self,row:usize)->Option<FieldCell> { self.rows.get(row).cloned() }
    fn model_tracker(&self)->&dyn slint::ModelTracker { &self.notify }
}
struct ProjectedRow {
    data: FieldTableRow,
    track: TrackId,
    rank: u64,
    #[cfg(test)]
    checked: bool,
    #[cfg(test)]
    identity: SharedString,
}
/// Keep this owner in active/retiring slots until the actual root projection is
/// released. Nested cell models also retain the lease when Slint clones a row.
/// Renderer/native copies remain separately accounted by the integration owner.
pub struct ProjectedPage {
    pub stamp: ProjectionStamp,
    pub logical_start: u64,
    rows: Vec<ProjectedRow>,
    _lease: Arc<FieldUiLease>,
}
impl ProjectedPage {
    /// logical_start must come from the original current dense-rank witness.
    /// Physical collection chunks with holes need existing DenseDisplay assembly
    /// before publication; a physical ordinal never becomes a guessed rank.
    pub fn new(
        page: &FieldPage,
        logical_start: u64,
        budget: &FieldUiBudget,
    ) -> Result<Rc<Self>, String> {
        if page.rows().len() > 128 || page.columns().len() > MAX_FIELDS {
            return Err(invalid("Invalid field page shape"));
        }
        let lease = budget
            .reserve(UI_FIELD_PAGE_BYTES)
            .map_err(|e| e.to_string())?;
        let mut rows = Vec::new();
        rows.try_reserve_exact(page.rows().len())
            .map_err(|_| invalid("Row allocation failed"))?;
        if rows.capacity() * std::mem::size_of::<ProjectedRow>() > 128 * 128 {
            return Err(invalid("Row capacity exceeds UI envelope"));
        }
        for (index, row) in page.rows().iter().enumerate() {
            let mut values = Vec::new();
            values
                .try_reserve_exact(page.columns().len())
                .map_err(|_| invalid("Cell allocation failed"))?;
            if values.capacity() * std::mem::size_of::<SharedString>() > 33 * 64 {
                return Err(invalid("Cell capacity exceeds UI envelope"));
            }
            let mut segments = Vec::with_capacity(page.columns().len());
            for column in 0..page.columns().len() {
                let value = page
                    .cell(index, column)
                    .ok_or_else(|| invalid("Invalid field cell"))?;
                let split = value.contains('\0');
                let display: SharedString = if split {
                    value.replace('\0', ", ").as_str().into()
                } else {
                    value.into()
                };
                values.push(display.clone());
                // A marker-only final segment has no displayed native text. Its
                // state comes from the bounded SQL/page writer, not the glyph.
                let trailing_marker = page.cell_marker(index, column)
                    .is_some_and(|offset| offset == 0 || value.as_bytes().get(offset - 1) == Some(&0));
                // Both presentations share a single native value's text.
                // Split cells keep their separate value boundaries and the
                // passive joined label used by accessibility/legacy views.
                let cell_values = if split {
                    ModelRc::new(CellModel {
                        values: value.split('\0').map(SharedString::from).collect::<Vec<_>>(),
                        _lease: lease.clone(),
                        notify: ModelNotify::default(),
                    })
                } else {
                    ModelRc::new(CellModel {
                        values: [display.clone()],
                        _lease: lease.clone(),
                        notify: ModelNotify::default(),
                    })
                };
                segments.push(FieldCell { trailing_marker, values: cell_values });
            }
            let accessible_name = accessible_label(&values)?;
            let data = FieldTableRow {
                values: ModelRc::new(CellModel {
                    values,
                    _lease: lease.clone(),
                    notify: ModelNotify::default(),
                }),
                segments: ModelRc::new(SegmentModel {rows:segments, _lease:lease.clone(), notify:ModelNotify::default()}),
                accessible_name,
            };
            rows.push(ProjectedRow {
                data,
                track: row.id(),
                rank: row.rank(),
                #[cfg(test)]
                checked: row.checked(),
                #[cfg(test)]
                identity: format!("t:{}", row.id().get()).into(),
            });
        }
        Ok(Rc::new(Self {
            stamp: page.stamp(),
            logical_start,
            rows,
            _lease: lease,
        }))
    }
    pub fn len(&self) -> usize {
        self.rows.len()
    }
}
fn accessible_label(values: &[SharedString]) -> Result<SharedString, String> {
    // A one-column table already owns exactly the accessible text. Keep that
    // allocation shared, including its Unicode and generated ellipsis bytes.
    if let [value] = values
        && value.len() <= 1536
    {
        return Ok(value.clone());
    }
    let capacity = values.iter().map(|s| s.len()).sum::<usize>()
        + 2 * values.len().saturating_sub(1);
    let mut accessible = String::new();
    accessible.try_reserve_exact(capacity.min(1536))
        .map_err(|_| invalid("Accessible label allocation failed"))?;
    let mut truncated = false;
    for (index, value) in values.iter().enumerate() {
        if index > 0 {
            append_label(&mut accessible, ", ", &mut truncated);
        }
        append_label(&mut accessible, value, &mut truncated);
    }
    if truncated {
        let mut end = accessible.len().min(1533);
        while !accessible.is_char_boundary(end) {
            end -= 1;
        }
        accessible.truncate(end);
        accessible.push('…');
    }
    Ok(accessible.as_str().into())
}
fn append_label(output: &mut String, text: &str, truncated: &mut bool) {
    if *truncated {
        return;
    }
    let mut end = text.len().min(1536 - output.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    output.push_str(&text[..end]);
    *truncated = end < text.len();
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowHandle {
    pub stamp: ProjectionStamp,
    pub track: TrackId,
    pub rank: u64,
    pub logical_index: u64,
}
struct State {
    stamp: Option<ProjectionStamp>,
    total: usize,
    pages: [Option<Rc<ProjectedPage>>; 2],
    aliases: [Option<Rc<ProjectedPage>>; 2],
}
/// A global scalar row_count with at most two resident page payloads. row_data
/// only returns cached data/placeholder; viewport demand is explicit/coalesced.
pub struct FieldRowsModel {
    state: RefCell<State>,
    notify: ModelNotify,
    wanted: Cell<Option<FieldWindow>>,
    // One fixed placeholder shared by cold delegates, never an allocation or
    // a hydration request on each row_data/paint. Its fixed model overhead is
    // covered by the header/registry projection envelope in the composed host.
    placeholder: FieldTableRow,
}
impl Default for FieldRowsModel {
    fn default() -> Self {
        Self {
            state: RefCell::new(State {
                stamp: None,
                total: 0,
                pages: [None, None],
                aliases: [None, None],
            }),
            notify: ModelNotify::default(),
            wanted: Cell::new(None),
            placeholder: FieldTableRow {
                values: ModelRc::default(),
                segments: ModelRc::default(),
                accessible_name: "Loading song".into(),
            },
        }
    }
}
impl FieldRowsModel {
    /// Called only inside the controller's original WidthAdoption transaction.
    /// Pages retain their original stamp/lease; only the proven view is aliased.
    pub fn width_preflight(
        &self,
        proof: &super::collections_binding::WidthAdoption,
    ) -> Result<(), String> {
        let old = proof.old_projection();
        let new = proof.new_projection();
        let state = self.state.borrow();
        if state.stamp != Some(old)
            || old.database_revision != new.database_revision
            || old.scope_id != new.scope_id
            || old.scope_revision != new.scope_revision
            || old.registry.extraction_revision != new.registry.extraction_revision
            || new.display_generation <= old.display_generation
            || state.total as u64 != proof.count()
        {
            return Err(invalid("Stale width-only field projection"));
        }
        Ok(())
    }
    pub fn rebind_width(
        &self,
        proof: &super::collections_binding::WidthAdoption,
    ) -> Result<(), String> {
        self.width_preflight(proof)?;
        let mut state = self.state.borrow_mut();
        state.aliases = state.pages.clone();
        state.stamp = Some(proof.new_projection());
        self.wanted.set(None);
        Ok(())
    }
    pub fn replace_compatible(
        &self,
        stamp: ProjectionStamp,
        total: usize,
        pages: [Option<Rc<ProjectedPage>>; 2],
    ) -> Result<[Option<Rc<ProjectedPage>>; 2], String> {
        self.replace(stamp, total, pages)
    }
    pub fn replace(
        &self,
        stamp: ProjectionStamp,
        total: usize,
        pages: [Option<Rc<ProjectedPage>>; 2],
    ) -> Result<[Option<Rc<ProjectedPage>>; 2], String> {
        // Either half may still be loading after a viewport change. In
        // particular, backward scrolling retains the old first page as the
        // new second page; it must release the evicted page immediately.
        if total > i32::MAX as usize {
            return Err(invalid("Invalid bounded field model shape"));
        }
        for page in pages.iter().flatten() {
            let held_alias = {
                let state = self.state.borrow();
                state.stamp == Some(stamp)
                    && state
                        .aliases
                        .iter()
                        .flatten()
                        .any(|held| Rc::ptr_eq(held, page))
            };
            if (page.stamp != stamp && !held_alias)
                || page
                    .logical_start
                    .checked_add(page.len() as u64)
                    .is_none_or(|end| end > total as u64)
            {
                return Err(invalid("Stale or invalid dense field page"));
            }
        }
        if let (Some(a), Some(b)) = (&pages[0], &pages[1])
            && (b.logical_start != a.logical_start + 128 || a.len() != 128)
        {
            return Err(invalid("Field pages must form one fixed adjacent window"));
        }
        let (old, reset, mut changed, changed_len) = {
            let mut state = self.state.borrow_mut();
            let reset = state.stamp != Some(stamp) || state.total != total;
            // At most two old and two incoming pages contribute intervals.
            // Keep those intervals on the stack instead of allocating and
            // sorting up to 512 individual row indexes on each publication.
            let mut changed = [(0usize, 0usize); 4];
            let mut changed_len = 0;
            if !reset {
                for page in state.pages.iter().chain(pages.iter()).flatten() {
                    if state
                        .pages
                        .iter()
                        .flatten()
                        .any(|old| Rc::ptr_eq(old, page))
                        && pages.iter().flatten().any(|new| Rc::ptr_eq(new, page))
                    {
                        continue;
                    }
                    changed[changed_len] = (
                        page.logical_start as usize,
                        page.logical_start as usize + page.len(),
                    );
                    changed_len += 1;
                }
            }
            if state.stamp != Some(stamp) {
                self.wanted.set(None);
            }
            state.aliases = std::array::from_fn(|i| {
                state.aliases[i]
                    .as_ref()
                    .filter(|alias| pages.iter().flatten().any(|page| Rc::ptr_eq(alias, page)))
                    .cloned()
            });
            let old = std::mem::replace(&mut state.pages, pages);
            state.stamp = Some(stamp);
            state.total = total;
            (old, reset, changed, changed_len)
        };
        if reset {
            self.notify.reset();
        } else {
            changed[..changed_len].sort_unstable();
            let mut notified_end = 0;
            for &(start, end) in &changed[..changed_len] {
                for index in start.max(notified_end)..end {
                    self.notify.row_changed(index);
                }
                notified_end = notified_end.max(end);
            }
        }
        Ok(old)
    }
    pub fn retire(&self) -> [Option<Rc<ProjectedPage>>; 2] {
        self.wanted.set(None);
        let old = {
            let mut state = self.state.borrow_mut();
            state.stamp = None;
            state.total = 0;
            state.aliases = [None, None];
            std::mem::take(&mut state.pages)
        };
        self.notify.reset();
        old
    }
    /// Keep the scalar extent/stamp so hidden-table release cannot reset the
    /// repeater's scroll or selected row. No payload means no row authority.
    /// Notify changed ranges after ending the borrow, just as compatible refill.
    pub fn suspend_payload(&self) {
        let (old, total) = {
            let mut state = self.state.borrow_mut();
            state.aliases = [None, None];
            (std::mem::take(&mut state.pages), state.total)
        };
        for page in old.iter().flatten() {
            let start = page.logical_start as usize;
            for index in start..start.saturating_add(page.len()).min(total) {
                self.notify.row_changed(index);
            }
        }
    }
    #[cfg(test)]
    pub fn viewport(&self, first: u64, visible: usize) -> Result<bool, String> {
        let state = self.state.borrow();
        let resident = state.pages[0].as_ref().map(|page| FieldWindow {
            first: page.logical_start,
        });
        let window =
            FieldWindow::for_viewport(first, visible, resident).map_err(|e| e.to_string())?;
        if resident == Some(window) {
            let covered = state.pages[1]
                .as_ref()
                .or(state.pages[0].as_ref())
                .map(|page| page.logical_start + page.len() as u64)
                .unwrap_or(0);
            let needed = first
                .checked_add(visible as u64)
                .and_then(|end| end.checked_add(8))
                .ok_or_else(|| invalid("Viewport rank overflow"))?
                .min(state.total as u64);
            if needed <= covered {
                self.wanted.set(None);
                return Ok(false);
            }
        }
        let changed = self.wanted.get() != Some(window);
        self.wanted.set(Some(window));
        Ok(changed)
    }
    #[cfg(test)]
    pub fn take_demand(&self) -> Option<FieldWindow> {
        self.wanted.take()
    }
    pub fn handle(&self, index: u64) -> Option<RowHandle> {
        let state = self.state.borrow();
        let stamp = state.stamp?;
        let row = find_row(&state, index)?;
        Some(RowHandle {
            stamp,
            track: row.track,
            rank: row.rank,
            logical_index: index,
        })
    }
    #[cfg(test)]
    pub fn accepts(&self, handle: RowHandle) -> bool {
        self.handle(handle.logical_index) == Some(handle)
    }
    pub fn list_model(self: &Rc<Self>) -> ModelRc<slint::StandardListViewItem> {
        ModelRc::new(ListModel(self.clone()))
    }
    #[cfg(test)]
    pub fn cells_model(self: &Rc<Self>) -> ModelRc<SongCell> {
        ModelRc::new(CellsModel(self.clone()))
    }
}

#[cfg(test)]
#[path = "../../dev/tests/table_payload_suspension.rs"]
mod payload_suspension_tests;
fn find_row(state: &State, index: u64) -> Option<&ProjectedRow> {
    for page in state.pages.iter().flatten() {
        if let Some(offset) = index.checked_sub(page.logical_start)
            && let Some(row) = page.rows.get(usize::try_from(offset).ok()?)
        {
            return Some(row);
        }
    }
    None
}
impl Model for FieldRowsModel {
    type Data = FieldTableRow;
    fn row_count(&self) -> usize {
        self.state.borrow().total
    }
    fn row_data(&self, index: usize) -> Option<Self::Data> {
        let state = self.state.borrow();
        if index >= state.total {
            return None;
        }
        Some(
            find_row(&state, index as u64)
                .map(|row| row.data.clone())
                .unwrap_or_else(|| self.placeholder.clone()),
        )
    }
    fn model_tracker(&self) -> &dyn slint::ModelTracker {
        &self.notify
    }
}
struct ListModel(Rc<FieldRowsModel>);
impl Model for ListModel {
    type Data = slint::StandardListViewItem;
    fn row_count(&self) -> usize {
        self.0.row_count()
    }
    fn row_data(&self, index: usize) -> Option<Self::Data> {
        self.0.row_data(index).map(|row| {
            let mut item = slint::StandardListViewItem::default();
            item.text = row.accessible_name;
            item
        })
    }
    fn model_tracker(&self) -> &dyn slint::ModelTracker {
        self.0.model_tracker()
    }
}
#[cfg(test)]
struct CellsModel(Rc<FieldRowsModel>);
#[cfg(test)]
impl Model for CellsModel {
    type Data = SongCell;
    fn row_count(&self) -> usize {
        self.0.row_count()
    }
    fn row_data(&self, index: usize) -> Option<Self::Data> {
        let state = self.0.state.borrow();
        if index >= state.total {
            return None;
        }
        Some(
            find_row(&state, index as u64)
                .map(|row| SongCell {
                    identity: row.identity.clone(),
                    checked: row.checked,
                    ready: true,
                    ..Default::default()
                })
                .unwrap_or_default(),
        )
    }
    fn model_tracker(&self) -> &dyn slint::ModelTracker {
        self.0.model_tracker()
    }
}
/// Headers keep the original publication's stable field and full stamp. The
/// shared owner must also match its original ScopeStamp before admitting work.
pub struct HeaderAuthority {
    scope: String,
    display: String,
    fields: FieldColumns,
    query: Query,
}
impl HeaderAuthority {
    pub fn new(
        stamp: ProjectionStamp,
        scope: &str,
        display: &str,
        registry: &FieldRegistry,
        query: Query,
    ) -> Result<Self, String> {
        if scope.is_empty()
            || display.is_empty()
            || scope.len() > 512
            || display.len() > 512
            || registry.presentation_revision != stamp.registry.presentation_revision
            || registry.extraction_revision != stamp.registry.extraction_revision
            || stamp.registry.incarnation == 0
        {
            return Err(invalid("Invalid header publication"));
        }
        Ok(Self {
            scope: scope.into(),
            display: display.into(),
            fields: FieldColumns::from_registry(registry).map_err(|e| e.to_string())?,
            query,
        })
    }
    fn field(&self, token: &str, scope: &str, display: &str) -> Result<FieldId, String> {
        if scope != self.scope || display != self.display || token.len() > 20 {
            return Err(invalid("Stale field header"));
        }
        let id = FieldId::new(token.parse().map_err(|_| invalid("Invalid field token"))?)
            .map_err(|e| e.to_string())?;
        if token != id.get().to_string() || !self.fields.fields().any(|field| field == id) {
            return Err(invalid("Unavailable field header"));
        }
        Ok(id)
    }
    pub fn sort(&self, token: &str, scope: &str, display: &str) -> Result<Query, String> {
        let field = self.field(token, scope, display)?;
        let current = self.query.field().unwrap_or(match self.query.column() {
            kouphonic::query::SortColumn::Title => FieldId::TITLE,
            kouphonic::query::SortColumn::Artist => FieldId::ARTIST,
            kouphonic::query::SortColumn::Album => FieldId::ALBUM,
            kouphonic::query::SortColumn::Date => FieldId::DATE,
        });
        let direction = if current == field && self.query.direction() == Direction::Ascending {
            Direction::Descending
        } else {
            Direction::Ascending
        };
        Ok(self.query.with_field_order(field, direction))
    }
    pub fn resize(
        &self,
        token: &str,
        width: f32,
        scope: &str,
        display: &str,
    ) -> Result<(FieldId, u16), String> {
        let id = self.field(token, scope, display)?;
        if !width.is_finite() || !(40.0..=2000.0).contains(&width) {
            return Err(invalid("Invalid field width"));
        }
        Ok((id, width.round() as u16))
    }
}

#[cfg(test)]
mod model_tests {
    use super::*;
    use kouphonic::library_fields::projection::RegistryStamp;
    use slint::private_unstable_api::re_exports::{
        ModelChangeListener, ModelChangeListenerContainer,
    };
    use std::pin::Pin;

    fn stamp() -> ProjectionStamp {
        ProjectionStamp {
            registry: RegistryStamp {
                incarnation: 1,
                presentation_revision: 1,
                extraction_revision: 1,
            },
            database_revision: 1,
            scope_id: 1,
            scope_revision: 1,
            display_generation: 1,
        }
    }
    fn page(start: u64, budget: &FieldUiBudget) -> Rc<ProjectedPage> {
        let columns = FieldColumns::from_registry(&FieldRegistry::default()).unwrap();
        let values = vec!["Synthetic 音楽"; columns.len()];
        let mut builder = kouphonic::page::PageBudget::new()
            .reserve_fields(columns)
            .unwrap();
        for rank in start..start + 128 {
            builder
                .push(TrackId::new(rank as i64 + 1).unwrap(), rank, false, &values)
                .unwrap();
        }
        ProjectedPage::new(&builder.finish(stamp(), start, 128, None), start, budget).unwrap()
    }
    struct Observer {
        model: Rc<FieldRowsModel>,
        rows: Rc<RefCell<Vec<(usize, bool)>>>,
        resets: Rc<Cell<usize>>,
    }
    impl ModelChangeListener for Observer {
        fn row_changed(self: Pin<&Self>, row: usize) {
            // Notification callbacks must be able to inspect the published model.
            self.rows
                .borrow_mut()
                .push((row, self.model.handle(row as u64).is_some()));
        }
        fn row_added(self: Pin<&Self>, _: usize, _: usize) {
            panic!("unexpected add");
        }
        fn row_removed(self: Pin<&Self>, _: usize, _: usize) {
            panic!("unexpected remove");
        }
        fn reset(self: Pin<&Self>) {
            self.resets.set(self.resets.get() + 1);
            let _ = self.model.row_count();
        }
    }
    #[test]
    fn collection_models_sparse_backward_window_retires_only_evicted_rows() {
        let budget = FieldUiBudget::default();
        let model = Rc::new(FieldRowsModel::default());
        let retained = page(128, &budget);
        model
            .replace(
                stamp(),
                512,
                [Some(retained.clone()), Some(page(256, &budget))],
            )
            .unwrap();
        let handle = model.handle(128).unwrap();
        let retiring = model.row_data(256).unwrap();
        let changes = Rc::new(RefCell::new(Vec::new()));
        let resets = Rc::new(Cell::new(0));
        let observer = Box::pin(ModelChangeListenerContainer::new(Observer {
            model: model.clone(),
            rows: changes.clone(),
            resets: resets.clone(),
        }));
        model
            .model_tracker()
            .attach_peer(observer.as_ref().model_peer());

        // Backward demand is [0,128]; its first page has not arrived yet.
        drop(
            model
                .replace(stamp(), 512, [None, Some(retained.clone())])
                .unwrap(),
        );
        assert_eq!(budget.used_bytes(), 2 * UI_FIELD_PAGE_BYTES);
        drop(retiring);
        assert_eq!(budget.used_bytes(), UI_FIELD_PAGE_BYTES);
        assert_eq!(model.handle(128), Some(handle));
        assert!(model.handle(256).is_none());
        assert_eq!(model.row_data(0).unwrap().accessible_name, "Loading song");
        assert_eq!(
            &*changes.borrow(),
            &(256..384).map(|i| (i, false)).collect::<Vec<_>>()
        );
        assert_eq!(resets.get(), 0);

        changes.borrow_mut().clear();
        let first = page(0, &budget);
        drop(
            model
                .replace(stamp(), 512, [Some(first.clone()), Some(retained.clone())])
                .unwrap(),
        );
        assert_eq!(
            &*changes.borrow(),
            &(0..128).map(|i| (i, true)).collect::<Vec<_>>()
        );
        changes.borrow_mut().clear();
        drop(
            model
                .replace(stamp(), 512, [Some(first), Some(retained)])
                .unwrap(),
        );
        assert!(changes.borrow().is_empty());
        assert_eq!(resets.get(), 0);
    }
    #[test]
    fn collection_models_replacement_notifies_overlapping_ranges_once_and_fences_reset() {
        let budget = FieldUiBudget::default();
        let model = Rc::new(FieldRowsModel::default());
        model
            .replace(
                stamp(),
                512,
                [Some(page(0, &budget)), Some(page(128, &budget))],
            )
            .unwrap();
        let old_handle = model.handle(0).unwrap();
        let changes = Rc::new(RefCell::new(Vec::new()));
        let resets = Rc::new(Cell::new(0));
        let observer = Box::pin(ModelChangeListenerContainer::new(Observer {
            model: model.clone(),
            rows: changes.clone(),
            resets: resets.clone(),
        }));
        model
            .model_tracker()
            .attach_peer(observer.as_ref().model_peer());
        drop(
            model
                .replace(
                    stamp(),
                    512,
                    [Some(page(0, &budget)), Some(page(128, &budget))],
                )
                .unwrap(),
        );
        assert_eq!(
            &*changes.borrow(),
            &(0..256).map(|i| (i, true)).collect::<Vec<_>>()
        );
        changes.borrow_mut().clear();
        let mut next = stamp();
        next.display_generation += 1;
        assert!(
            model
                .replace(next, 512, [Some(page(0, &budget)), None])
                .is_err()
        );
        assert_eq!(model.handle(0), Some(old_handle));
        assert!(changes.borrow().is_empty());
        drop(model.replace(next, 0, [None, None]).unwrap());
        assert_eq!(resets.get(), 1);
        assert!(changes.borrow().is_empty());
        assert!(model.handle(0).is_none());
        assert_eq!(budget.used_bytes(), 0);
    }
    #[test]
    fn collection_paging_single_value_text_is_shared_and_nested_models_keep_lease() {
        let budget = FieldUiBudget::default();
        let projected = page(0, &budget);
        let row = projected.rows[0].data.clone();
        for column in 0..row.values.row_count() {
            let joined = row.values.row_data(column).unwrap();
            let cell = row.segments.row_data(column).unwrap();
            assert!(!cell.trailing_marker);
            assert_eq!(cell.values.row_count(), 1);
            let single = cell.values.row_data(0).unwrap();
            assert_eq!(joined.as_str(), "Synthetic 音楽");
            assert_eq!(joined.as_str().as_ptr(), single.as_str().as_ptr());
        }
        let joined = row.values;
        let single = row.segments.row_data(0).unwrap().values;
        drop(row.segments);
        drop(projected);
        assert_eq!(budget.used_bytes(), UI_FIELD_PAGE_BYTES);
        assert_eq!(joined.row_data(0).unwrap(), single.row_data(0).unwrap());
        drop(joined);
        assert_eq!(budget.used_bytes(), UI_FIELD_PAGE_BYTES);
        drop(single);
        assert_eq!(budget.used_bytes(), 0);
    }
}
