//! Bounded borrowed page admission and Slint row projection; no Application or I/O.
use super::SongRow;
#[cfg(test)]
use kouphonic::application::Command;
use kouphonic::{
    page::{MAX_PAGE_ROWS, MAX_ROW_STRING_BYTES, PAGE_RESERVED_BYTES, Page, PageStamp},
    query::TrackId,
};
use slint::{Model, ModelNotify, SharedString};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};

/// One admitted Slint projection. Immutable SharedString clones share text;
/// ContinuousModel retains two pages and the fixed viewport at most 128 slots.
/// Backend reservations and retiring UI text have separate ownership bounds.
pub(super) struct SongModel {
    data: RefCell<ProjectedRows>,
    pub(super) stamp: Cell<PageStamp>,
    pub(super) payload_bytes: Cell<usize>,
    pub(super) notify: ModelNotify,
}
#[derive(Default)]
struct ProjectedRows {
    rows: Vec<SongRow>,
    ids: Vec<TrackId>,
}

/// Borrowed proof of the complete payload bound; contains no projected strings.
#[derive(Clone, Copy)]
struct AdmittedPage<'a> {
    page: &'a Page,
    reserved: usize,
}
pub(super) const UI_TITLE_SCALARS: usize = 96;
pub(super) const UI_ARTIST_SCALARS: usize = 48;
pub(super) const UI_ALBUM_SCALARS: usize = 48;
pub(super) fn projected_text(value: &str, limit: usize) -> std::borrow::Cow<'_, str> {
    if value.char_indices().nth(limit).is_none() {
        return std::borrow::Cow::Borrowed(value);
    }
    let end = value.char_indices().nth(limit - 1).unwrap().0;
    let mut text = String::with_capacity(end + '…'.len_utf8());
    text.push_str(&value[..end]);
    text.push('…');
    std::borrow::Cow::Owned(text)
}
impl SongModel {
    pub(super) fn new() -> Self {
        Self {
            data: RefCell::default(),
            stamp: Cell::new(PageStamp::default()),
            payload_bytes: Cell::new(0),
            notify: ModelNotify::default(),
        }
    }
    fn admit(page: &Page) -> Result<AdmittedPage<'_>, &'static str> {
        let rows = page.rows();
        if rows.len() > MAX_PAGE_ROWS
            || rows
                .iter()
                .any(|row| row.string_bytes() > MAX_ROW_STRING_BYTES)
            || page.string_bytes() > PAGE_RESERVED_BYTES
        {
            return Err("The library page exceeds the display payload limit.");
        }
        // Reserve the worst case BEFORE projecting: four-byte Unicode scalars,
        // accessibility's second text owner, separators and four terminators.
        let reserved = rows.len()
            * (2 * 4 * (UI_TITLE_SCALARS + UI_ARTIST_SCALARS + UI_ALBUM_SCALARS + 32) + 16);
        if reserved > PAGE_RESERVED_BYTES {
            return Err("The Slint page exceeds the display payload limit.");
        }
        Ok(AdmittedPage { page, reserved })
    }
    #[cfg(test)]
    pub(super) fn replace(&self, page: &Page) -> Result<(), &'static str> {
        self.publish(Self::admit(page)?);
        Ok(())
    }
    fn publish(&self, admitted: AdmittedPage<'_>) {
        let AdmittedPage { page, reserved } = admitted;
        let rows = page.rows();
        // Drop the model's prior text before allocating the new owner. Slint's
        // bounded repeaters can retain one retiring page until the reset runs.
        self.clear();
        let mut ui_rows = Vec::with_capacity(rows.len());
        let mut ids = Vec::with_capacity(rows.len());
        for row in rows {
            let title = projected_text(row.title(), UI_TITLE_SCALARS);
            let artist = projected_text(row.artist(), UI_ARTIST_SCALARS);
            let album = projected_text(row.album(), UI_ALBUM_SCALARS);
            let date = projected_text(row.date(), 32);
            let accessible_name = format!("{title}, {artist}, {album}, {date}");
            ui_rows.push(SongRow {
                title: SharedString::from(title.as_ref()),
                artist: SharedString::from(artist.as_ref()),
                album: SharedString::from(album.as_ref()),
                date: SharedString::from(date.as_ref()),
                accessible_name: accessible_name.as_str().into(),
            });
            ids.push(row.id());
        }
        *self.data.borrow_mut() = ProjectedRows { rows: ui_rows, ids };
        self.stamp.set(page.stamp());
        self.payload_bytes.set(reserved);
        self.notify.reset();
    }
    pub(super) fn clear(&self) {
        {
            let mut data = self.data.borrow_mut();
            data.rows.clear();
            data.ids.clear();
        }
        self.payload_bytes.set(0);
        self.notify.reset();
    }
    pub(super) fn track(&self, index: usize, generation: u64) -> Option<TrackId> {
        (self.stamp.get().query_generation == generation)
            .then(|| self.data.borrow().ids.get(index).copied())
            .flatten()
    }
    pub(super) fn selected_index(&self, selected: Option<TrackId>) -> i32 {
        self.data
            .borrow()
            .ids
            .iter()
            .position(|id| Some(*id) == selected)
            .map_or(-1, |index| index as i32)
    }
}
impl Model for SongModel {
    type Data = SongRow;
    fn row_count(&self) -> usize {
        self.data.borrow().rows.len()
    }
    fn row_data(&self, row: usize) -> Option<SongRow> {
        self.data.borrow().rows.get(row).cloned()
    }
    fn model_tracker(&self) -> &dyn slint::ModelTracker {
        &self.notify
    }
}
/// StandardListView uses the already admitted label allocation; the adapter
/// adds no text cache and forwards reset notifications to its bounded model.
#[cfg(test)]
pub(super) struct SongListModel(pub(super) Rc<SongModel>);
#[cfg(test)]
impl Model for SongListModel {
    type Data = slint::language::StandardListViewItem;
    fn row_count(&self) -> usize {
        self.0.row_count()
    }
    fn row_data(&self, row: usize) -> Option<Self::Data> {
        self.0.row_data(row).map(|row| {
            let mut item = Self::Data::default();
            item.text = row.accessible_name;
            item
        })
    }
    fn model_tracker(&self) -> &dyn slint::ModelTracker {
        self.0.model_tracker()
    }
}
#[cfg(test)]
pub(super) fn selection_command(model: &SongModel, generation: u64, index: i32) -> Option<Command> {
    let track = model.track(usize::try_from(index).ok()?, generation)?;
    Some(Command::Select {
        track,
        query_generation: generation,
    })
}
#[cfg(test)]
pub(super) fn activation_command(
    model: &SongModel,
    generation: u64,
    index: i32,
) -> Option<Command> {
    let track = model.track(usize::try_from(index).ok()?, generation)?;
    Some(Command::Activate {
        track,
        stamp: model.stamp.get(),
    })
}
/// A global index model with exactly two bounded text owners. The viewport
/// asks the application for pages; row_data only borrows cached projections.
pub(super) struct ContinuousModel {
    pub(super) pages: RefCell<Vec<(u64, Rc<SongModel>)>>,
    pub(super) count: Cell<usize>,
    pub(super) stamp: Cell<PageStamp>,
    pub(super) viewport: Cell<[u64; 2]>,
    pub(super) notify: ModelNotify,
    placeholder: SongRow,
}
impl ContinuousModel {
    /// Bounded visible stable identities only. The composition owner uses these
    /// for SQL point inspection and artwork demand, never all library identities.
    /// Missing/projected-old rows are excluded; callbacks cannot schedule I/O.
    #[allow(dead_code)]
    pub(super) fn visible_identities(
        &self,
        first: i32,
        count: usize,
    ) -> Vec<(i32, TrackId, PageStamp)> {
        let first = first.max(0);
        (0..count.min(MAX_PAGE_ROWS))
            .filter_map(|slot| {
                let index = first.checked_add(slot as i32)?;
                let (id, stamp) = self.identity(index)?;
                (stamp == self.stamp.get()).then_some((index, id, stamp))
            })
            .collect()
    }
    pub(super) fn new() -> Self {
        Self {
            pages: RefCell::new(Vec::with_capacity(2)),
            count: Cell::new(0),
            stamp: Cell::new(PageStamp::default()),
            viewport: Cell::new([0, MAX_PAGE_ROWS as u64]),
            notify: ModelNotify::default(),
            placeholder: SongRow {
                title: "Loading…".into(),
                accessible_name: "Loading song".into(),
                ..Default::default()
            },
        }
    }
    /// Read-only publication admission. A settled poll must not cancel a held
    /// gesture merely because it visits the model again.
    pub(super) fn would_update(
        &self,
        count: u64,
        stamp: PageStamp,
        sources: &[Arc<Page>],
        offsets: [u64; 2],
    ) -> bool {
        if self.count.get() != count.min(i32::MAX as u64) as usize
            || self.stamp.get() != stamp
            || self.viewport.get() != offsets
        {
            return true;
        }
        let pages = self.pages.borrow();
        pages
            .iter()
            .any(|(offset, page)| !offsets.contains(offset) || page.stamp.get() != stamp)
            || sources.iter().any(|source| {
                source.stamp() == stamp
                    && offsets.contains(&source.offset())
                    && !pages.iter().any(|(offset, _)| *offset == source.offset())
            })
    }
    pub(super) fn update(
        &self,
        count: u64,
        stamp: PageStamp,
        sources: &[Arc<Page>],
        offsets: [u64; 2],
    ) -> Result<(), &'static str> {
        // Complete borrowed validation precedes every observable mutation.
        // Two stack slots retain references only, never a third rich page.
        let mut admitted = [None; 2];
        for offset in offsets {
            if usize::try_from(offset)
                .ok()
                .and_then(|n| n.checked_add(MAX_PAGE_ROWS))
                .is_none()
            {
                return Err("Viewport offset exceeds the display index limit.");
            }
        }
        for source in sources
            .iter()
            .filter(|p| p.stamp() == stamp && offsets.contains(&p.offset()))
        {
            let slot = offsets
                .iter()
                .position(|offset| *offset == source.offset())
                .expect("matching offset");
            if admitted[slot].is_none() {
                admitted[slot] = Some(SongModel::admit(source)?);
            }
        }
        self.viewport.set(offsets);
        let count = count.min(i32::MAX as u64) as usize;
        let count_changed = self.count.replace(count) != count;
        let stamp_changed = self.stamp.replace(stamp) != stamp;
        let reset = count_changed || stamp_changed;
        let mut pages = self.pages.borrow_mut();
        let mut evicted = [None; 2];
        let mut evicted_count = 0;
        pages.retain(|(offset, model)| {
            let keep = !reset && offsets.contains(offset) && model.stamp.get() == stamp;
            if !keep && !reset {
                evicted[evicted_count] = Some(*offset);
                evicted_count += 1;
            }
            keep
        });
        let mut changed = evicted_count != 0;
        for admission in admitted.into_iter().flatten() {
            let source = admission.page;
            if !pages.iter().any(|(offset, _)| *offset == source.offset()) {
                debug_assert!(pages.len() < 2);
                let model = Rc::new(SongModel::new());
                model.publish(admission);
                pages.push((source.offset(), model));
                changed = true;
            }
        }
        drop(pages);
        if reset {
            self.notify.reset();
        } else if changed {
            // Evicted rows now return placeholders even when no replacement
            // page has arrived. Invalidate bindings for both old and new rows.
            for offset in evicted.into_iter().flatten().chain(offsets) {
                for index in offset as usize..(offset as usize + MAX_PAGE_ROWS).min(count) {
                    self.notify.row_changed(index);
                }
            }
        }
        Ok(())
    }
    /// Retire projected identities before the next sort publication. Notifications
    /// run after the page borrow ends, so callbacks can safely read placeholders.
    pub(super) fn retire_for_sort(&self) {
        self.clear_pages();
        self.notify.reset();
    }
    /// Close has no further row publication; releasing the two owners is enough.
    pub(super) fn clear_pages(&self) {
        self.pages.borrow_mut().clear();
    }
    pub(super) fn identity(&self, index: i32) -> Option<(TrackId, PageStamp)> {
        let index = usize::try_from(index).ok()?;
        self.pages.borrow().iter().find_map(|(offset, page)| {
            index
                .checked_sub(*offset as usize)
                .filter(|i| *i < MAX_PAGE_ROWS)
                .and_then(|i| {
                    page.track(i, self.stamp.get().query_generation)
                        .map(|id| (id, page.stamp.get()))
                })
        })
    }
    pub(super) fn index(&self, id: Option<TrackId>) -> i32 {
        self.pages
            .borrow()
            .iter()
            .find_map(|(offset, page)| {
                let index = page.selected_index(id);
                (index >= 0).then(|| *offset as i32 + index)
            })
            .unwrap_or(-1)
    }
}
impl Model for ContinuousModel {
    type Data = SongRow;
    fn row_count(&self) -> usize {
        self.count.get()
    }
    fn row_data(&self, index: usize) -> Option<SongRow> {
        if index >= self.count.get() {
            return None;
        }
        Some(
            self.pages
                .borrow()
                .iter()
                .find_map(|(offset, page)| {
                    index
                        .checked_sub(*offset as usize)
                        .filter(|i| *i < MAX_PAGE_ROWS)
                        .and_then(|i| page.row_data(i))
                })
                .unwrap_or_else(|| self.placeholder.clone()),
        )
    }
    fn model_tracker(&self) -> &dyn slint::ModelTracker {
        &self.notify
    }
}
pub(super) struct ContinuousListModel(pub(super) Rc<ContinuousModel>);
impl Model for ContinuousListModel {
    type Data = slint::language::StandardListViewItem;
    fn row_count(&self) -> usize {
        self.0.row_count()
    }
    fn row_data(&self, index: usize) -> Option<Self::Data> {
        self.0.row_data(index).map(|row| {
            let mut item = slint::language::StandardListViewItem::default();
            item.text = row.accessible_name;
            item
        })
    }
    fn model_tracker(&self) -> &dyn slint::ModelTracker {
        self.0.model_tracker()
    }
}
pub(super) fn viewport_offsets(scroll_y: f32, row_height: f32) -> [u64; 2] {
    let row = ((-scroll_y).max(0.0) / row_height.max(1.0)).floor() as u64;
    let offset = row / MAX_PAGE_ROWS as u64 * MAX_PAGE_ROWS as u64;
    [offset, offset + MAX_PAGE_ROWS as u64]
}
