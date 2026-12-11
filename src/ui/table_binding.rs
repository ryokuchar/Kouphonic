//! One shared table input owner and <=256 live row identities. No worker poller.
use super::collections_binding::{CellBasis, WidthAdoption, WidthCommitProof};
use super::library_intent::{
    table_actions::{PressIntent, Refusal, TableActions},
    table_cells::TableCells,
};
use super::{MainWindow, SongCell, SongPress};
use kouphonic::{
    application::FieldActionProof,
    metadata::artwork::DemandStamp,
    query::TrackId,
    worker::collections::selection::{CaptureKind, Request, Response, ScopeStamp, Source},
};
use slint::{
    ComponentHandle, Model, ModelRc, SharedString,
    private_unstable_api::re_exports::{ItemWeak, WindowInner},
};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::Rc,
};

#[derive(Clone, Copy)]
pub struct Visible {
    pub index: usize,
    pub track: TrackId,
    pub checked: Option<bool>,
}
struct MenuReturnFocus {
    capture: SharedString,
    scope: SharedString,
    display: SharedString,
    target: ItemWeak,
}
pub struct WidthRetention {
    scope: ScopeStamp,
    incarnation: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetainRefusal {
    Unavailable,
    Busy,
    Stale,
    Incompatible,
    Exhausted,
}
#[derive(Clone, Copy)]
enum CheckIntent {
    Point(
        TrackId,
        bool,
        bool,
        Option<FieldActionProof>,
        Option<(usize, usize)>,
    ),
    All(bool, Option<FieldActionProof>),
}
impl CheckIntent {
    fn checked_for(self, track: TrackId, index: Option<usize>) -> Option<bool> {
        match self {
            Self::Point(_, value, true, _, Some((a, b)))
                if index.is_some_and(|index| index >= a.min(b) && index <= a.max(b)) =>
            {
                Some(value)
            }
            Self::Point(id, value, _, _, _) if id == track => Some(value),
            Self::All(value, _) => Some(value),
            _ => None,
        }
    }
}
pub struct Binding {
    #[cfg(feature = "row-input-diagnostics")]
    pub diagnostics: Option<Rc<super::row_input_diagnostics::Trace>>,
    pub actions: RefCell<TableActions>,
    pub cells: Rc<TableCells<SongCell>>,
    pub live: Cell<Option<ScopeStamp>>,
    pub incarnation: Cell<u64>,
    pub summary_current: Cell<bool>,
    pub visible: RefCell<Vec<Visible>>,
    cell_scope: Cell<Option<ScopeStamp>>,
    cell_projection: Cell<Option<kouphonic::library_fields::projection::ProjectionStamp>>,
    cell_order: Cell<Option<kouphonic::collections::selection::MemberOrder>>,
    header_checked: Cell<bool>,
    header_ready: Cell<bool>,
    display: Cell<u64>,
    queued: RefCell<Option<(u64, Request, Option<FieldActionProof>)>>,
    anchor: Cell<Option<(f32, f32)>>,
    menu_focus: RefCell<Option<MenuReturnFocus>>,
    document_required: Cell<bool>,
    document: Cell<Option<FieldActionProof>>,
    press_document: RefCell<Option<(String, FieldActionProof)>>,
    accepted_document: Cell<Option<FieldActionProof>>,
    operation_document: Cell<Option<FieldActionProof>>,
    interaction_capture: Cell<bool>,
    intents: RefCell<VecDeque<CheckIntent>>,
    active_intent: RefCell<Option<CheckIntent>>,
    deferred_scope: RefCell<Option<(Source, u64, u64, Option<FieldActionProof>)>>,
    navigation_drain: Cell<bool>,
    explicit_anchor: Cell<Option<usize>>,
    intended_count: Cell<Option<u64>>,
    check_revision: Cell<u64>,
    point_read: Cell<Option<(TrackId, u64)>>,
}
impl Default for Binding {
    fn default() -> Self {
        Self {
            #[cfg(feature = "row-input-diagnostics")]
            diagnostics: super::row_input_diagnostics::Trace::from_environment(),
            actions: RefCell::new(TableActions::default()),
            cells: Rc::new(TableCells::default()),
            live: Cell::new(None),
            incarnation: Cell::new(0),
            summary_current: Cell::new(false),
            visible: RefCell::new(Vec::with_capacity(256)),
            cell_scope: Cell::new(None),
            cell_projection: Cell::new(None),
            cell_order: Cell::new(None),
            header_checked: Cell::new(false),
            header_ready: Cell::new(false),
            display: Cell::new(0),
            queued: RefCell::new(None),
            anchor: Cell::new(None),
            menu_focus: RefCell::new(None),
            document_required: Cell::new(false),
            document: Cell::new(None),
            press_document: RefCell::new(None),
            accepted_document: Cell::new(None),
            operation_document: Cell::new(None),
            interaction_capture: Cell::new(false),
            intents: RefCell::new(VecDeque::new()),
            active_intent: RefCell::new(None),
            deferred_scope: RefCell::new(None),
            navigation_drain: Cell::new(false),
            explicit_anchor: Cell::new(None),
            intended_count: Cell::new(None),
            check_revision: Cell::new(0),
            point_read: Cell::new(None),
        }
    }
}
impl Binding {
    pub fn redirect_interaction_capture(&self, active: bool) {
        self.interaction_capture.set(active);
    }
    pub fn set_document(&self, view: &MainWindow, proof: Option<FieldActionProof>) {
        self.document_required.set(true);
        if self.document.replace(proof) != proof {
            Self::retire_before(view);
            self.press_document.borrow_mut().take();
            self.accepted_document.set(None);
        }
    }
    pub fn capture_document(&self) -> Option<FieldActionProof> {
        self.document.get()
    }
    pub fn accepted_document(&self) -> Option<FieldActionProof> {
        self.accepted_document.get()
    }
    pub fn open_detail_row_menu(&self, track: TrackId, anchor: (f32, f32)) -> Result<(), Refusal> {
        if self.queued.borrow().is_some() || self.interaction_capture.get() {
            return Err(Refusal::Busy);
        }
        let document = self.accepted_document.get().ok_or(Refusal::Stale)?;
        let request = self.actions.borrow_mut().open_menu(CaptureKind::SingleRow(track))?;
        self.anchor.set(Some(anchor));
        self.queue(request, Some(document));
        Ok(())
    }
    pub fn operation_document(&self, proof: Option<FieldActionProof>) {
        self.operation_document.set(proof);
    }
    pub fn has_queued(&self) -> bool {
        self.queued.borrow().is_some()
    }
    pub fn queue(&self, (local, request): (u64, Request), proof: Option<FieldActionProof>) {
        *self.queued.borrow_mut() = Some((local, request, proof));
    }
    pub fn discard_intents(&self) {
        self.intents.borrow_mut().clear();
        self.active_intent.borrow_mut().take();
        self.actions.borrow_mut().input_queued = false;
    }
    pub fn input_ready(&self) -> bool {
        self.point_input_ready() && !self.actions.borrow().reclaiming()
    }
    fn point_input_ready(&self) -> bool {
        self.live.get().is_some()
            && self.actions.borrow().scope().is_some()
            && self.intents.borrow().len() < 256
            && !self.navigation_drain.get()
    }
    pub fn presentation_current(&self) -> bool {
        !self.navigation_drain.get()
    }
    pub fn unsettled(&self) -> bool {
        !self.intents.borrow().is_empty()
            || self.active_intent.borrow().is_some()
            || self.actions.borrow().pending()
    }
    pub fn intended_all(&self) -> Option<bool> {
        if let Some(entry) = self.intents.borrow().back() {
            return match entry {
                CheckIntent::All(value, _) => Some(*value),
                _ => None,
            };
        }
        match *self.active_intent.borrow() {
            Some(CheckIntent::All(value, _)) => Some(value),
            _ => None,
        }
    }
    pub fn displayed_count(&self, authoritative: u64) -> u64 {
        self.intended_count.get().unwrap_or(authoritative)
    }
    pub fn accept_count(&self, authoritative: u64) {
        if !self.unsettled() && self.summary_current.get() {
            self.intended_count.set(Some(authoritative));
        }
    }
    fn intended(&self, track: TrackId, fallback: bool) -> bool {
        let index = self
            .visible
            .borrow()
            .iter()
            .find(|r| r.track == track)
            .map(|r| r.index);
        self.intents
            .borrow()
            .iter()
            .rev()
            .find_map(|entry| entry.checked_for(track, index))
            .or_else(|| {
                self.active_intent
                    .borrow()
                    .as_ref()
                    .and_then(|entry| entry.checked_for(track, index))
            })
            .unwrap_or(fallback)
    }
    fn advance_checks(&self) {
        self.check_revision.set(
            self.check_revision
                .get()
                .checked_add(1)
                .expect("Checkbox revision exhausted"),
        );
    }
    pub fn point_requested(&self, track: TrackId) {
        self.point_read
            .set(Some((track, self.check_revision.get())));
    }
    pub fn publish_read(&self, view: &MainWindow, track: TrackId, checked: bool) {
        if let Some((expected, revision)) = self.point_read.get()
            && expected == track
        {
            self.point_read.set(None);
            // A completed write is also newer than an older acknowledged
            // read. Keep the current projection or request a fresh cold bit.
            if revision != self.check_revision.get() {
                return;
            }
        }
        self.publish_check(view, track, checked);
    }
    fn enqueue_point(
        &self,
        view: &MainWindow,
        track: TrackId,
        checked: bool,
        shift: bool,
        document: Option<FieldActionProof>,
    ) -> Result<(), String> {
        if !self.point_input_ready() {
            return Err("Selection input is unavailable or its intent buffer is full.".into());
        }
        if !shift {
            let old = self
                .visible
                .borrow()
                .iter()
                .find(|r| r.track == track)
                .and_then(|r| r.checked)
                .ok_or("Track checkbox value is unknown")?;
            if let Some(count) = self.intended_count.get() {
                let count = if old == checked {
                    count
                } else if checked {
                    count.checked_add(1).ok_or("Intended count exhausted")?
                } else {
                    count
                        .checked_sub(1)
                        .ok_or("Intended count is inconsistent")?
                };
                self.intended_count.set(Some(count));
                let total = self.cells.row_count() as u64;
                self.header_checked.set(total > 0 && count == total);
                view.set_table_all_checked(total > 0 && count == total);
                view.set_table_selection_partial(count > 0 && count < total);
            }
        } else {
            self.intended_count.set(None);
        }
        let mut intents = self.intents.borrow_mut();
        let collapse = match intents.back_mut() {
            Some(CheckIntent::Point(id, value, false, proof, _))
                if *id == track && !shift && *proof == document =>
            {
                *value = checked;
                true
            }
            _ => false,
        };
        if !collapse {
            let range = if shift {
                self.explicit_anchor.get().zip(
                    self.visible
                        .borrow()
                        .iter()
                        .find(|r| r.track == track)
                        .map(|r| r.index),
                )
            } else {
                None
            };
            intents.push_back(CheckIntent::Point(track, checked, shift, document, range));
        }
        drop(intents);
        self.advance_checks();
        self.actions.borrow_mut().input_queued = true;
        self.summary_current.set(false);
        let target = self
            .visible
            .borrow()
            .iter()
            .find(|r| r.track == track)
            .map(|r| r.index);
        let anchor = self.explicit_anchor.get();
        if !shift {
            self.explicit_anchor.set(target);
        }
        let rows = self.visible.borrow().clone();
        for row in rows {
            if row.track == track
                || (shift
                    && anchor
                        .zip(target)
                        .is_some_and(|(a, b)| row.index >= a.min(b) && row.index <= a.max(b)))
            {
                self.publish_intended(view, row.track, checked);
            }
        }
        if self.intents.borrow().len() == 256 {
            for row in self.visible.borrow().iter() {
                if let Some(mut cell) = self.cells.row_data(row.index) {
                    cell.ready = false;
                    self.cells.publish_if_changed(
                        self.incarnation.get(),
                        row.index,
                        row.track,
                        cell,
                    );
                }
            }
        }
        view.set_table_has_checked(false);
        Ok(())
    }
    fn publish_intended(&self, _view: &MainWindow, track: TrackId, checked: bool) {
        let item = self
            .visible
            .borrow()
            .iter()
            .find(|r| r.track == track)
            .copied();
        if let Some(item) = item {
            if item.checked != Some(checked) {
                self.actions.borrow_mut().presses.retire_changed_check(track);
            }
            if let Some(row) = self
                .visible
                .borrow_mut()
                .iter_mut()
                .find(|r| r.track == track)
            {
                row.checked = Some(checked);
            }
            let mut cell = self.cells.row_data(item.index).unwrap_or_default();
            cell.checked = checked;
            cell.ready = true;
            self.cells
                .publish_if_changed(self.incarnation.get(), item.index, track, cell);
        }
    }
    pub fn next_proved(&self) -> Option<(u64, Request, Option<FieldActionProof>)> {
        if let Some(request) = self.queued.borrow_mut().take() {
            return Some(request);
        }
        if let Some((local, request)) = self.actions.borrow_mut().next() {
            return Some((local, request, self.operation_document.get()));
        }
        if self.actions.borrow().pending() {
            return None;
        }
        self.active_intent.borrow_mut().take();
        let entry = self.intents.borrow_mut().pop_front();
        if self.intents.borrow().len() == 255 {
            for row in self.visible.borrow().iter() {
                if let Some(mut cell) = self.cells.row_data(row.index) {
                    cell.ready = row.checked.is_some();
                    self.cells.publish_if_changed(
                        self.incarnation.get(),
                        row.index,
                        row.track,
                        cell,
                    );
                }
            }
        }
        self.actions.borrow_mut().input_queued = !self.intents.borrow().is_empty();
        if let Some(entry) = entry {
            let (request, proof) = match entry {
                CheckIntent::Point(track, checked, shift, proof, _) => (
                    self.actions.borrow_mut().click(track, checked, shift).ok(),
                    proof,
                ),
                CheckIntent::All(checked, proof) => {
                    self.actions.borrow_mut().select_all(checked).ok()?;
                    (self.actions.borrow_mut().next(), proof)
                }
            };
            if let Some((local, request)) = request {
                *self.active_intent.borrow_mut() = Some(entry);
                self.operation_document.set(proof);
                return Some((local, request, proof));
            }
            self.discard_intents();
        }
        if self.navigation_drain.replace(false) {
            self.actions.borrow_mut().leave();
            if let Some((source, query, display, proof)) = self.deferred_scope.borrow_mut().take() {
                self.operation_document.set(proof);
                let _ = self
                    .actions
                    .borrow_mut()
                    .replace_scope(source, query, display);
            }
            return self
                .actions
                .borrow_mut()
                .next()
                .map(|(id, r)| (id, r, self.operation_document.get()));
        }
        None
    }
    pub fn suspend_width(
        &self,
        view: &MainWindow,
        proof: &WidthCommitProof,
    ) -> Result<WidthRetention, RetainRefusal> {
        let scope = self.live.get().ok_or(RetainRefusal::Unavailable)?;
        if scope != proof.old_scope()
            || self.cell_scope.get() != Some(scope)
            || self.cell_projection.get() != Some(proof.old_projection())
            || self.cell_order.get() != Some(proof.old_basis().order())
        {
            return Err(RetainRefusal::Stale);
        }
        if self.queued.borrow().is_some() || !self.actions.borrow_mut().suspend_presentation() {
            return Err(RetainRefusal::Busy);
        }
        view.invoke_retire_table_keyboard();
        Self::retire_before(view);
        self.live.set(None);
        self.summary_current.set(false);
        self.header_ready.set(false);
        view.set_table_scope("".into());
        self.next_display(view);
        Ok(WidthRetention {
            scope,
            incarnation: self.incarnation.get(),
        })
    }
    pub fn width_preflight(
        &self,
        held: &WidthRetention,
        proof: &WidthAdoption,
    ) -> Result<(), RetainRefusal> {
        if held.scope != proof.old_scope()
            || self.cell_scope.get() != Some(held.scope)
            || self.incarnation.get() != held.incarnation
            || self.live.get().is_some()
            || self.cell_projection.get() != Some(proof.old_projection())
            || self.cells.row_count() as u64 != proof.count()
        {
            return Err(RetainRefusal::Stale);
        }
        Ok(())
    }
    pub fn adopt_width(
        &self,
        view: &MainWindow,
        held: WidthRetention,
        proof: &WidthAdoption,
    ) -> Result<(), (RetainRefusal, WidthRetention)> {
        if let Err(error) = self.width_preflight(&held, proof) {
            return Err((error, held));
        }
        if self.actions.borrow().scope() != Some(proof.new_scope().token) {
            return Err((RetainRefusal::Stale, held));
        }
        Self::retire_before(view);
        self.live.set(Some(proof.new_scope()));
        self.cell_scope.set(Some(proof.new_scope()));
        self.cell_projection.set(Some(proof.new_projection()));
        self.cell_order.set(Some(proof.new_basis().order()));
        self.summary_current.set(true);
        view.set_table_scope(Self::scope_key(proof.new_scope()).into());
        self.next_display(view);
        Ok(())
    }
    pub fn discard_width(&self, view: &MainWindow, _held: WidthRetention) {
        self.leave(view);
    }
    pub fn publish_visible_compatible(
        &self,
        view: &MainWindow,
        count: usize,
        rows: &[Visible],
        basis: &CellBasis,
    ) -> Result<(), &'static str> {
        if self.live.get() != Some(basis.scope()) {
            return Err("Stale compatible cell basis");
        }
        if self.cell_projection.get() != Some(basis.projection())
            || self.cell_order.get() != Some(basis.order())
        {
            self.cell_scope.set(None);
        }
        self.publish_visible(view, count, rows)?;
        self.cell_projection.set(Some(basis.projection()));
        self.cell_order.set(Some(basis.order()));
        Ok(())
    }
    pub fn selection_ready(&self) -> bool {
        self.live.get().is_some() && self.actions.borrow().selection_ready()
    }
    /// Publish before mutating root header properties. Even mixed->mixed changes
    /// may invalidate a held pointer; C calls invalidate_header for that case.
    pub fn invalidate_header(&self, _view: &MainWindow) { /* Descriptors retain logical header state; caption-only progress does not retire a press. */
    }
    pub fn publish_all_state(&self, view: &MainWindow, checked: bool, ready: bool) {
        if self.header_checked.get() != checked || self.header_ready.get() != ready {
            self.invalidate_header(view);
            self.header_checked.set(checked);
            self.header_ready.set(ready);
        }
    }
    pub fn select_all(&self, view: &MainWindow, desired: bool) -> Result<(), String> {
        if !self.input_ready() {
            return Err("Selection input is unavailable or its intent buffer is full.".into());
        }
        if self.actions.borrow().all_pending()
            && self
                .intents
                .borrow()
                .iter()
                .all(|i| matches!(i, CheckIntent::All(..)))
        {
            self.actions.borrow_mut().cancel_all();
        }
        self.intents
            .borrow_mut()
            .push_back(CheckIntent::All(desired, self.document.get()));
        self.advance_checks();
        self.intended_count.set(Some(if desired {
            self.cells.row_count() as u64
        } else {
            0
        }));
        self.actions.borrow_mut().input_queued = true;
        self.summary_current.set(false);
        let rows = self.visible.borrow().clone();
        for row in rows {
            self.publish_intended(view, row.track, desired);
        }
        self.header_checked.set(desired);
        self.header_ready.set(true);
        view.set_table_all_checked(desired);
        view.set_table_selection_partial(false);
        view.set_table_has_checked(false);
        Ok(())
    }
    pub fn scope_key(stamp: ScopeStamp) -> String {
        format!(
            "s:{}:{}:{}:{}:{}",
            stamp.token.table_scope(),
            stamp.token.query_epoch(),
            stamp.token.display_epoch(),
            stamp.library_revision,
            stamp.content_revision()
        )
    }
    #[cfg_attr(feature = "row-input-diagnostics", track_caller)]
    pub fn retire_before(view: &MainWindow) {
        #[cfg(feature = "row-input-diagnostics")]
        super::row_input_diagnostics::retirement();
        view.invoke_retire_table_presses();
    }
    fn next_display(&self, view: &MainWindow) {
        let serial = self
            .display
            .get()
            .checked_add(1)
            .expect("table display identity exhausted");
        self.display.set(serial);
        view.set_table_display(format!("d:{serial}").into());
    }
    pub fn replace_scope(
        &self,
        view: &MainWindow,
        source: Source,
        query: u64,
        display: u64,
    ) -> Result<(), String> {
        view.invoke_retire_table_keyboard();
        Self::retire_before(view);
        self.header_ready.set(false);
        self.live.set(None);
        self.summary_current.set(false);
        self.visible.borrow_mut().clear();
        self.cells.retire();
        view.set_table_scope("".into());
        self.next_display(view);
        self.explicit_anchor.set(None);
        self.intended_count.set(None);
        // A previous navigation can still own the drain after its last reply
        // has arrived. Replace its deferred destination with this latest one.
        if self.navigation_drain.get() || self.unsettled() {
            *self.deferred_scope.borrow_mut() =
                Some((source, query, display, self.operation_document.get()));
            self.navigation_drain.set(true);
            Ok(())
        } else {
            self.actions
                .borrow_mut()
                .replace_scope(source, query, display)
                .map_err(|e| format!("{e:?}"))
        }
    }
    pub fn adopt_scope(&self, view: &MainWindow, stamp: ScopeStamp) {
        Self::retire_before(view);
        self.live.set(Some(stamp));
        self.summary_current.set(true);
        view.set_table_has_checked(false);
        view.set_table_scope(Self::scope_key(stamp).into());
        self.next_display(view);
    }
    pub fn suspend_presentation(&self, view: &MainWindow) -> bool {
        if self.queued.borrow().is_some() || !self.actions.borrow_mut().suspend_presentation() {
            return false;
        }
        view.invoke_retire_table_keyboard();
        Self::retire_before(view);
        self.live.set(None);
        self.summary_current.set(false);
        self.header_ready.set(false);
        self.visible.borrow_mut().clear();
        self.cells.retire();
        view.set_table_scope("".into());
        self.next_display(view);
        true
    }
    pub fn adopt_rebound(
        &self,
        view: &MainWindow,
        summary: kouphonic::worker::collections::selection::CheckedSummary,
    ) {
        Self::retire_before(view);
        self.live.set(Some(summary.stamp));
        self.summary_current.set(true);
        view.set_table_scope(Self::scope_key(summary.stamp).into());
        view.set_table_has_checked(summary.checked_count > 0);
        self.next_display(view);
    }
    pub fn publish_visible(
        &self,
        view: &MainWindow,
        count: usize,
        rows: &[Visible],
    ) -> Result<(), &'static str> {
        if rows.len() > 256 {
            return Err("Too many visible rows");
        }
        Self::retire_before(view);
        let old = self.incarnation.get();
        let incarnation = old.checked_add(1).ok_or("Table incarnation exhausted")?;
        let compatible = self.live.get().is_some() && self.cell_scope.get() == self.live.get();
        self.cells.reconcile(
            count,
            incarnation,
            &rows.iter().map(|r| (r.index, r.track)).collect::<Vec<_>>(),
            compatible,
        )?;
        self.cell_scope.set(self.live.get());
        self.incarnation.set(incarnation);
        *self.visible.borrow_mut() = rows.to_vec();
        for row in rows {
            let value = SongCell {
                identity: format!("t:{}", row.track.get()).into(),
                checked: row.checked.unwrap_or(false),
                ready: row.checked.is_some(),
                artwork: self.cells.row_data(row.index).unwrap_or_default().artwork,
            };
            self.cells
                .publish_if_changed(incarnation, row.index, row.track, value);
        }
        self.next_display(view);
        Ok(())
    }
    fn pending_check(&self, view: &MainWindow, track: TrackId, range: bool) {
        Self::retire_before(view);
        self.summary_current.set(false);
        let targets: Vec<_> = self
            .visible
            .borrow()
            .iter()
            .filter(|row| range || row.track == track)
            .copied()
            .collect();
        for item in targets {
            if let Some(row) = self
                .visible
                .borrow_mut()
                .iter_mut()
                .find(|row| row.track == item.track)
            {
                row.checked = None;
            }
            let mut cell = self.cells.row_data(item.index).unwrap_or_default();
            cell.ready = false;
            self.cells
                .publish(self.incarnation.get(), item.index, item.track, cell);
        }
        self.next_display(view);
    }
    pub fn publish_check(&self, view: &MainWindow, track: TrackId, checked: bool) {
        self.publish_intended(view, track, self.intended(track, checked));
    }
    /// A completed range changes more than its endpoint. Retire all visible
    /// checkbox projections and reconcile them through current SQL point reads.
    pub fn invalidate_checks(&self, view: &MainWindow) {
        let track = self.visible.borrow().first().map(|row| row.track);
        if let Some(track) = track {
            self.pending_check(view, track, true);
        }
    }
    pub fn stamp_current(&self, stamp: DemandStamp) -> bool {
        self.live.get().is_some_and(|s| {
            s.library_revision == stamp.library_revision
                && s.content_revision() == stamp.content_revision
                && s.token.table_scope() == stamp.table_scope
        }) && self
            .visible
            .borrow()
            .iter()
            .any(|r| r.track == stamp.track_id)
    }
    pub fn has_visible_artwork(&self, track: TrackId) -> bool {
        self.visible.borrow().iter().find(|row| row.track == track).is_some_and(|row| {
            self.cells.row_data(row.index).is_some_and(|cell| cell.artwork.size().width != 0)
        })
    }
    pub fn clear_artwork(&self, _view: &MainWindow, stamp: DemandStamp) {
        if !self.stamp_current(stamp) {
            return;
        }
        let item = self
            .visible
            .borrow()
            .iter()
            .find(|r| r.track == stamp.track_id)
            .copied();
        if let Some(item) = item {
            let mut cell = self.cells.row_data(item.index).unwrap_or_default();
            if cell.artwork.size().width == 0 {
                return;
            }
            cell.artwork = Default::default();
            self.cells
                .publish(self.incarnation.get(), item.index, item.track, cell);
        }
    }
    /// Release only image properties. Keep SQL scope/checks, explicit Shift
    /// anchor, readiness and keyboard focus under their original owners.
    pub fn clear_all_artwork(&self, _view: &MainWindow) {
        for item in self.visible.borrow().iter() {
            let Some(mut cell) = self.cells.row_data(item.index) else {
                continue;
            };
            if cell.artwork.size().width == 0 {
                continue;
            }
            cell.artwork = Default::default();
            self.cells
                .publish(self.incarnation.get(), item.index, item.track, cell);
        }
    }
    pub fn publish_artwork(
        &self,
        _view: &MainWindow,
        stamp: DemandStamp,
        image: slint::Image,
    ) -> bool {
        if !self.stamp_current(stamp) {
            return false;
        }
        let item = self
            .visible
            .borrow()
            .iter()
            .find(|r| r.track == stamp.track_id)
            .copied();
        let Some(item) = item else { return false };
        let mut cell = self.cells.row_data(item.index).unwrap_or_default();
        if cell.artwork == image {
            return true;
        }
        cell.artwork = image;
        self.cells
            .publish(self.incarnation.get(), item.index, item.track, cell)
    }
    pub fn leave(&self, view: &MainWindow) {
        view.invoke_retire_table_keyboard();
        Self::retire_before(view);
        self.live.set(None);
        self.deferred_scope.borrow_mut().take();
        if view.get_closing() {
            self.discard_intents();
            self.navigation_drain.set(false);
            self.actions.borrow_mut().leave();
        } else if self.unsettled() {
            self.navigation_drain.set(true);
        } else {
            self.actions.borrow_mut().leave();
        }
        self.visible.borrow_mut().clear();
        self.cells.retire();
        view.set_table_scope("".into());
        view.set_song_cells(ModelRc::default());
        view.set_detail_cells(ModelRc::default());
        self.next_display(view);
    }
    pub fn accept(
        &self,
        view: &MainWindow,
        ticket: u64,
        response: &Response,
    ) -> Result<(), String> {
        #[cfg(feature = "row-input-diagnostics")]
        if let Some(trace) = &self.diagnostics {
            super::row_input_diagnostics::selection_reply(trace, ticket, response);
        }
        let hidden = self.interaction_capture.get();
        if !self.actions.borrow().reply_preserves_presses(ticket, response, hidden) && !matches!(
            response,
            Response::Click { .. } | Response::All { .. } | Response::Point(_)
        ) {
            Self::retire_before(view);
        }
        self.actions
            .borrow_mut()
            .accept_with_capture_visibility(ticket, response, hidden)
            .map_err(|e| format!("{e:?}"))?;
        if matches!(response, Response::Click { .. } | Response::All { .. }) {
            self.advance_checks();
        }
        if matches!(
            response,
            Response::Click {
                range_pending: false
            }
        ) {
            self.active_intent.borrow_mut().take();
        }
        if matches!(response, Response::All { .. }) && !self.actions.borrow().all_pending() {
            self.active_intent.borrow_mut().take();
        }
        let menu = self.actions.borrow().menu().filter(|m| m.ready);
        if menu.is_some() && self.interaction_capture.get() {
            self.anchor.take();
            // The Coordinator reads this same original ready descriptor only
            // after its Reply has been consumed/dropped. No legacy popup too.
            return Ok(());
        }
        if let Some(menu) = menu
            && let Some((x, y)) = self.anchor.take()
        {
            #[cfg(feature = "row-input-diagnostics")]
            if let Some(trace) = &self.diagnostics {
                trace.record(
                    54,
                    [
                        menu.serial,
                        super::row_input_diagnostics::float(x),
                        super::row_input_diagnostics::float(y),
                        1,
                        0,
                    ],
                );
                super::row_input_diagnostics::capture(trace, 55, menu.token);
            }
            let capture: SharedString = format!("m:{}", menu.serial).into();
            let window = WindowInner::from_pub(view.window());
            self.menu_focus.replace(Some(MenuReturnFocus {
                capture: capture.clone(),
                scope: view.get_table_scope(),
                display: view.get_table_display(),
                target: window.focus_item.borrow().clone(),
            }));
            view.invoke_open_song_menu(
                capture,
                menu.kind == CaptureKind::Checked,
                x,
                y,
            );
        }
        Ok(())
    }
    pub fn next(&self) -> Option<(u64, Request)> {
        self.next_proved()
            .map(|(local, request, _)| (local, request))
    }
    fn validate(&self, view: &MainWindow, p: &SongPress) -> Option<PressIntent> {
        let stamp = self.live.get()?;
        if !p.valid
            || !view.get_main_content_visible()
            || p.scope.as_str() != Self::scope_key(stamp)
            || p.scope != view.get_table_scope()
            || p.display != view.get_table_display()
            || !view.get_ready()
            || view.get_closing()
            || view.get_sort_pending()
            || view.get_track_table_busy()
            || view.get_eq_visible()
            || view.get_metadata_dialog_open()
            || view.get_source_confirm_open()
            || !(view.get_songs_visible() || view.get_section() == 4)
        {
            return None;
        }
        if view.get_section() == 4 && !view.get_detail_available() {
            return None;
        }
        if p.action == 0 && !self.point_input_ready() {
            return None;
        }
        if matches!(p.action, 4 | 11 | 12) && self.unsettled() {
            return None;
        }
        if p.action == 10
            && (!self.header_ready.get()
                || !self.input_ready()
                || p.capture.as_str()
                    != format!(
                        "h:all:{}",
                        if view.get_table_selection_partial() {
                            "1"
                        } else {
                            "0"
                        }
                    )
                || p.checked != self.header_checked.get()
                || view.get_collection_modal())
        {
            return None;
        }
        if matches!(p.action, 4 | 11 | 12) && !self.summary_current.get() {
            return None;
        }
        let track = if (0..=3).contains(&p.action) {
            if view.get_collection_modal() {
                return None;
            }
            let index = usize::try_from(p.index).ok()?;
            let row = self
                .visible
                .borrow()
                .iter()
                .find(|r| r.index == index && format!("t:{}", r.track.get()) == p.identity.as_str())
                .copied()?;
            // SingleRow captures depend on this exact realized identity, never
            // the separately reconciled checkbox projection. Other row actions
            // retain their original checkbox-coherence admission.
            if p.action != 1 && row.checked != Some(p.checked) {
                return None;
            }
            Some(row.track)
        } else {
            if p.index != -1 || !p.identity.is_empty() {
                return None;
            }
            if matches!(p.action, 4 | 11 | 12) {
                if !view.get_table_has_checked() || view.get_collection_modal() {
                    return None;
                }
            } else if p.action != 10 {
                let menu = self.actions.borrow().menu()?;
                if !menu.ready
                    || p.capture.as_str() != format!("m:{}", menu.serial)
                    || view.get_song_menu_capture() != p.capture
                {
                    return None;
                }
                if p.action == 8 && (view.get_section() != 4 || menu.kind == CaptureKind::Checked) {
                    return None;
                }
            }
            None
        };
        Some(PressIntent {
            track,
            index: p.index,
            scope: p.scope.to_string(),
            display: p.display.to_string(),
            capture: p.capture.to_string(),
            checked: p.checked,
            shift: p.shift,
            action: p.action,
        })
    }
}
fn descriptor(native: PressIntent) -> SongPress {
    SongPress {
        valid: true,
        identity: native
            .track
            .map(|id| format!("t:{}", id.get()))
            .unwrap_or_default()
            .into(),
        scope: native.scope.into(),
        display: native.display.into(),
        capture: native.capture.into(),
        index: native.index,
        checked: native.checked,
        shift: native.shift,
        action: native.action,
    }
}

/// Immutable native arguments are dispatched before generated controls move focus.
pub fn register(view: &MainWindow, dispatch: Rc<dyn Fn(PressIntent, f32, f32)>) -> Rc<Binding> {
    view.set_table_authority_attached(true);
    let binding = Rc::new(Binding::default());
    #[cfg(feature = "row-input-diagnostics")]
    super::row_input_diagnostics::register(view, &binding);
    view.set_song_cells(ModelRc::from(binding.cells.clone()));
    view.set_detail_cells(ModelRc::from(binding.cells.clone()));
    {
        let b = binding.clone();
        let weak = view.as_weak();
        view.on_table_press_begin(move |p| {
            let Some(v) = weak.upgrade() else {
                return "".into();
            };
            #[cfg(feature = "row-input-diagnostics")]
            super::row_input_diagnostics::sample(&b, &v, Some(&p));
            let ticket = b
                .validate(&v, &p)
                .and_then(|p| b.actions.borrow_mut().presses.begin(p))
                .unwrap_or_default();
            b.press_document.borrow_mut().take();
            if !ticket.is_empty() {
                if let Some(proof) = b.document.get() {
                    *b.press_document.borrow_mut() = Some((ticket.clone(), proof));
                } else if b.document_required.get() {
                    b.actions.borrow_mut().presses.cancel(&ticket);
                    return "".into();
                }
            }
            #[cfg(feature = "row-input-diagnostics")]
            if let Some(trace) = &b.diagnostics {
                let t = super::row_input_diagnostics::ticket(&ticket);
                if !ticket.is_empty() {
                    trace.active_press.set(t);
                }
                trace.record(
                    20,
                    [
                        u64::from(!ticket.is_empty()),
                        t[0],
                        t[1],
                        p.action as u64,
                        0,
                    ],
                );
            }
            ticket.into()
        });
    }
    {
        let b = binding.clone();
        let weak = view.as_weak();
        view.on_table_press_consume(move |ticket, p| {
            let Some(v) = weak.upgrade() else {
                return SongPress::default();
            };
            let document = b
                .press_document
                .borrow_mut()
                .take()
                .filter(|(key, _)| key == ticket.as_str())
                .map(|(_, proof)| proof);
            if b.document_required.get() && (document.is_none() || document != b.document.get()) {
                b.actions.borrow_mut().presses.cancel(&ticket);
                return SongPress::default();
            }
            b.accepted_document.set(document);
            #[cfg(feature = "row-input-diagnostics")]
            super::row_input_diagnostics::sample(&b, &v, Some(&p));
            let Some(native) = b.validate(&v, &p) else {
                #[cfg(feature = "row-input-diagnostics")]
                if let Some(trace) = &b.diagnostics {
                    let t = super::row_input_diagnostics::ticket(&ticket);
                    trace.record(21, [0, t[0], t[1], 1, 0]);
                    if trace.active_press.get() == t {
                        trace.active_press.set([0; 2]);
                    }
                }
                b.actions.borrow_mut().presses.cancel(&ticket);
                return SongPress::default();
            };
            let accepted = b
                .actions
                .borrow_mut()
                .presses
                .consume(&ticket, &native)
                .map(descriptor)
                .unwrap_or_default();
            #[cfg(feature = "row-input-diagnostics")]
            if let Some(trace) = &b.diagnostics {
                let t = super::row_input_diagnostics::ticket(&ticket);
                trace.record(21, [u64::from(accepted.valid), t[0], t[1], 0, 0]);
                if trace.active_press.get() == t {
                    trace.active_press.set([0; 2]);
                }
            }
            accepted
        });
    }
    {
        let b = binding.clone();
        let weak = view.as_weak();
        view.on_table_press_validate(move |p| {
            let Some(v) = weak.upgrade() else {
                return SongPress::default();
            };
            if b.document_required.get() && b.document.get().is_none() {
                return SongPress::default();
            }
            b.accepted_document.set(b.document.get());
            b.validate(&v, &p)
                .and_then(|p| b.actions.borrow_mut().presses.immediate(p))
                .map(descriptor)
                .unwrap_or_default()
        });
    }
    {
        let b = binding.clone();
        view.on_table_press_cancel(move |ticket| {
            #[cfg(feature = "row-input-diagnostics")]
            if let Some(trace) = &b.diagnostics {
                let t = super::row_input_diagnostics::ticket(&ticket);
                if trace.active_press.get() == t {
                    trace.record(22, [t[0], t[1], 0, 0, 0]);
                    trace.active_press.set([0; 2]);
                }
            }
            b.actions.borrow_mut().presses.cancel(&ticket)
        });
    }
    {
        let b = binding.clone();
        view.on_table_press_retired(move || {
            #[cfg(feature = "row-input-diagnostics")]
            if let Some(trace) = &b.diagnostics {
                let t = trace.active_press.replace([0; 2]);
                if t != [0; 2] {
                    trace.record(31, [t[0], t[1], 0, 0, 0]);
                }
            }
            b.actions.borrow_mut().presses.invalidate().into()
        });
    }
    {
        let b = binding.clone();
        let weak = view.as_weak();
        view.on_table_intent(move |p, x, y| {
            if !p.valid {
                return;
            }
            #[cfg(feature = "row-input-diagnostics")]
            if let Some(trace) = &b.diagnostics {
                trace.record(
                    23,
                    [
                        p.action as u64,
                        super::row_input_diagnostics::track(&p.identity),
                        p.index as u64,
                        0,
                        0,
                    ],
                );
            }
            let track = p
                .identity
                .strip_prefix("t:")
                .and_then(|id| id.parse().ok())
                .and_then(|id| TrackId::new(id).ok());
            // The descriptor was validated/consumed before this callback. Do not
            // resolve a potentially recycled index after a focus/publication callback.
            let native = PressIntent {
                track,
                index: p.index,
                scope: p.scope.to_string(),
                display: p.display.to_string(),
                capture: p.capture.to_string(),
                checked: p.checked,
                shift: p.shift,
                action: p.action,
            };
            match native.action {
                10 => {
                    let Some(v) = weak.upgrade() else { return };
                    // checked is the CURRENT header bit captured before focus.
                    if b.select_all(&v, !native.checked).is_ok() {
                        b.operation_document.set(b.accepted_document.get());
                    }
                }
                0 => {
                    let Some(v) = weak.upgrade() else { return };
                    let _ = b.enqueue_point(
                        &v,
                        native.track.unwrap(),
                        !native.checked,
                        native.shift,
                        b.accepted_document.get(),
                    );
                }
                _ => dispatch(native, x, y),
            }
        });
    }
    {
        let b = binding.clone();
        view.on_table_menu_dismissed(move |capture| {
            if b.actions
                .borrow()
                .menu()
                .is_some_and(|m| capture.as_str() == format!("m:{}", m.serial))
            {
                b.actions.borrow_mut().dismiss();
            }
        });
    }
    {
        let b = binding.clone();
        let weak = view.as_weak();
        view.on_table_menu_return_focus(move |capture| {
            let Some(view) = weak.upgrade() else { return false; };
            let mut saved = b.menu_focus.borrow_mut();
            if saved.as_ref().is_none_or(|origin| origin.capture != capture) {
                return false;
            }
            let Some(origin) = saved.take() else { return false; };
            drop(saved);
            if origin.scope != view.get_table_scope() || origin.display != view.get_table_display() {
                return false;
            }
            origin.target.upgrade().is_some_and(|target| {
                super::recovery_focus::restore_item(WindowInner::from_pub(view.window()), target)
            })
        });
    }
    binding
}
