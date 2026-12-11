//! Shared admission for cached, in-flight and completed library pages.
//!
//! String payload is reserved before SQL/materialization. This cap is not a
//! total-process memory claim: row storage, allocator metadata, SQLite and any
//! future UI/backend copies have separate ownership and verification gates.

use crate::query::TrackId;
use std::{
    error::Error,
    fmt,
    mem::size_of,
    sync::{Arc, Mutex, MutexGuard},
};

pub const MAX_PAGE_SLOTS: usize = 4;
pub const MAX_PAGE_ROWS: usize = 128;
pub const MAX_ROW_STRING_BYTES: usize = 2048;
pub const PAGE_RESERVED_BYTES: usize = 256 * 1024;
pub const TOTAL_RESERVED_BYTES: usize = MAX_PAGE_SLOTS * PAGE_RESERVED_BYTES;
pub const MAX_TITLE_SCALARS: usize = 224;
pub const MAX_ARTIST_SCALARS: usize = 128;
pub const MAX_ALBUM_SCALARS: usize = 128;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PageStamp {
    pub query_generation: u64,
    pub db_generation: u64,
}

/// Immutable strings have exact visible allocation extents (Box<str> has no
/// growable spare capacity). No owned row Clone is exposed: share the Page Arc.
#[derive(Debug)]
pub struct DisplayRow {
    id: TrackId,
    title: Box<str>,
    artist: Box<str>,
    album: Box<str>,
    date: Box<str>,
}

impl DisplayRow {
    pub fn id(&self) -> TrackId {
        self.id
    }
    pub fn title(&self) -> &str {
        &self.title
    }
    pub fn artist(&self) -> &str {
        &self.artist
    }
    pub fn album(&self) -> &str {
        &self.album
    }
    pub fn date(&self) -> &str {
        &self.date
    }
    pub fn string_bytes(&self) -> usize {
        self.title.len() + self.artist.len() + self.album.len() + self.date.len()
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BudgetMetrics {
    pub used_slots: usize,
    pub reserved_bytes: usize,
    pub actual_string_bytes: usize,
    pub row_capacity_bytes: usize,
    /// Conservative external collection payload admission, not measured usage.
    pub external_payload_bytes: usize,
    pub high_used_slots: usize,
    pub high_reserved_bytes: usize,
    pub high_actual_string_bytes: usize,
    pub high_row_capacity_bytes: usize,
    pub high_external_payload_bytes: usize,
}

#[derive(Debug, Default)]
struct BudgetState {
    metrics: BudgetMetrics,
}

impl BudgetState {
    fn update_highs(&mut self) {
        self.metrics.high_external_payload_bytes = self
            .metrics
            .high_external_payload_bytes
            .max(self.metrics.external_payload_bytes);
        let m = &mut self.metrics;
        m.high_used_slots = m.high_used_slots.max(m.used_slots);
        m.high_reserved_bytes = m.high_reserved_bytes.max(m.reserved_bytes);
        m.high_actual_string_bytes = m.high_actual_string_bytes.max(m.actual_string_bytes);
        m.high_row_capacity_bytes = m.high_row_capacity_bytes.max(m.row_capacity_bytes);
    }
}

/// All consumers for one library worker must share this budget, including its
/// clones. Reserving uses a brief accounting mutex, performs no capacity wait or
/// retry, and reports exhaustion explicitly.
#[derive(Debug, Clone, Default)]
pub struct PageBudget {
    state: Arc<Mutex<BudgetState>>,
}

impl PageBudget {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn metrics(&self) -> BudgetMetrics {
        self.lock().metrics
    }

    pub fn reserve(&self) -> Result<PageBuilder, PageError> {
        let mut reservation = self.reserve_slot()?;
        let mut rows = Vec::new();
        rows.try_reserve_exact(MAX_PAGE_ROWS)
            .map_err(|_| PageError::AllocationFailed)?;
        reservation.row_capacity_bytes = rows.capacity() * size_of::<DisplayRow>();
        {
            let mut state = self.lock();
            state.metrics.row_capacity_bytes += reservation.row_capacity_bytes;
            state.update_highs();
        }
        Ok(PageBuilder { rows, reservation })
    }

    /// SQL-only payloads retain the same slot and byte admission through final
    /// release, without allocating display rows they can never populate.
    pub(crate) fn reserve_external(&self) -> Result<ExternalReservation, PageError> {
        Ok(ExternalReservation(self.reserve_slot()?))
    }

    fn reserve_slot(&self) -> Result<Reservation, PageError> {
        {
            let mut state = self.lock();
            if state.metrics.used_slots == MAX_PAGE_SLOTS {
                return Err(PageError::BudgetExhausted);
            }
            state.metrics.used_slots += 1;
            state.metrics.reserved_bytes += PAGE_RESERVED_BYTES;
            state.update_highs();
        }
        // The guard exists before even the row array is allocated, and also
        // releases admission if this allocation fails.
        Ok(Reservation {
            budget: self.clone(),
            string_bytes: 0,
            row_capacity_bytes: 0,
            external_payload_bytes: 0,
        })
    }

    fn lock(&self) -> MutexGuard<'_, BudgetState> {
        // Private accounting performs no user callbacks or fallible operations
        // while locked. Recovering poison still permits ownership cleanup.
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }
}

#[derive(Debug)]
struct Reservation {
    budget: PageBudget,
    string_bytes: usize,
    row_capacity_bytes: usize,
    external_payload_bytes: usize,
}

/// Carries external SQL row/text charges only. It cannot be used as a display
/// builder or release the reservation independently of its retained payload.
#[derive(Debug)]
pub(crate) struct ExternalReservation(Reservation);
impl ExternalReservation {
    pub(crate) fn charge_external(
        &mut self,
        string_bytes: usize,
        row_bytes: usize,
    ) -> Result<(), PageError> {
        self.0.charge_external(string_bytes, row_bytes)
    }
}

impl Reservation {
    fn charge_external(&mut self, string_bytes: usize, row_bytes: usize) -> Result<(), PageError> {
        if string_bytes > PAGE_RESERVED_BYTES
            || self.external_payload_bytes != 0
            || row_bytes > PAGE_RESERVED_BYTES - string_bytes
            || string_bytes + row_bytes > PAGE_RESERVED_BYTES - self.row_capacity_bytes
        {
            return Err(PageError::RowLimit);
        }
        let mut state = self.budget.lock();
        state.metrics.external_payload_bytes += string_bytes + row_bytes;
        self.external_payload_bytes += string_bytes + row_bytes;
        state.update_highs();
        Ok(())
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        let mut state = self.budget.lock();
        state.metrics.used_slots -= 1;
        state.metrics.reserved_bytes -= PAGE_RESERVED_BYTES;
        state.metrics.actual_string_bytes -= self.string_bytes;
        state.metrics.row_capacity_bytes -= self.row_capacity_bytes;
        state.metrics.external_payload_bytes -= self.external_payload_bytes;
    }
}

/// An admitted materialization owner. Dropping on error/cancellation releases
/// its strings and reservation; finishing moves them into an immutable page.
#[derive(Debug)]
pub struct PageBuilder {
    // Field drop order frees the payload before releasing the reservation.
    rows: Vec<DisplayRow>,
    reservation: Reservation,
}

impl PageBuilder {
    /// Charge bounded external collection payloads before their SQL allocation.
    /// They share this reservation's lifetime without becoming display rows.
    pub fn charge_external(
        &mut self,
        string_bytes: usize,
        row_bytes: usize,
    ) -> Result<(), PageError> {
        self.reservation.charge_external(string_bytes, row_bytes)
    }
    pub fn push_projection(
        &mut self,
        id: TrackId,
        title: &str,
        artist: &str,
        album: &str,
    ) -> Result<(), PageError> {
        self.push_projection_with_date(id, title, artist, album, "")
    }
    pub fn push_projection_with_date(
        &mut self,
        id: TrackId,
        title: &str,
        artist: &str,
        album: &str,
        date: &str,
    ) -> Result<(), PageError> {
        if self.rows.len() >= MAX_PAGE_ROWS {
            return Err(PageError::RowLimit);
        }
        // Borrowed prefixes are chosen before allocation, so even an oversized
        // Unicode input is never copied into an unbounded intermediate string.
        let row = DisplayRow {
            id,
            title: copy_prefix(title, MAX_TITLE_SCALARS)?,
            artist: copy_prefix(artist, MAX_ARTIST_SCALARS)?,
            album: copy_prefix(album, MAX_ALBUM_SCALARS)?,
            date: copy_prefix(date, 32)?,
        };
        let bytes = row.string_bytes();
        debug_assert!(bytes <= MAX_ROW_STRING_BYTES);
        debug_assert!(self.reservation.string_bytes + bytes <= PAGE_RESERVED_BYTES);
        self.rows.push(row); // Capacity for all 128 rows was allocated at admission.
        self.reservation.string_bytes += bytes;
        let mut state = self.reservation.budget.lock();
        state.metrics.actual_string_bytes += bytes;
        state.update_highs();
        Ok(())
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
    pub fn string_bytes(&self) -> usize {
        self.reservation.string_bytes
    }

    /// Reverse at most 128 already admitted rows without a second payload.
    pub(crate) fn reverse_rows(&mut self) {
        self.rows.reverse();
    }

    pub fn finish(self, stamp: PageStamp) -> Arc<Page> {
        self.finish_at(stamp, 0)
    }
    pub fn finish_at(self, stamp: PageStamp, offset: u64) -> Arc<Page> {
        Arc::new(Page {
            rows: self.rows,
            offset,
            stamp,
            reservation: self.reservation,
        })
    }
}

fn copy_prefix(value: &str, scalar_limit: usize) -> Result<Box<str>, PageError> {
    let truncated = value.char_indices().nth(scalar_limit).is_some();
    let end = if truncated {
        value.char_indices().nth(scalar_limit - 1).unwrap().0
    } else {
        value.len()
    };
    let prefix = &value[..end];
    let mut text = String::new();
    text.try_reserve_exact(prefix.len() + if truncated { '…'.len_utf8() } else { 0 })
        .map_err(|_| PageError::AllocationFailed)?;
    text.push_str(prefix);
    if truncated {
        text.push('…');
    }
    Ok(text.into_boxed_str())
}

#[derive(Debug)]
pub struct Page {
    offset: u64,
    // Borrowed row references cannot outlive a page owner. No mutation/owned
    // extraction API allows the payload to survive outside its reservation.
    rows: Vec<DisplayRow>,
    stamp: PageStamp,
    reservation: Reservation,
}

impl Page {
    pub fn offset(&self) -> u64 {
        self.offset
    }
    pub fn rows(&self) -> &[DisplayRow] {
        &self.rows
    }
    pub fn stamp(&self) -> PageStamp {
        self.stamp
    }
    pub fn string_bytes(&self) -> usize {
        self.reservation.string_bytes
    }
    pub fn is_current(&self, stamp: PageStamp) -> bool {
        self.stamp == stamp
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageError {
    BudgetExhausted,
    RowLimit,
    AllocationFailed,
}

impl fmt::Display for PageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::BudgetExhausted => "All four library page reservations are still owned.",
            Self::RowLimit => "The library page exceeds its 128-row limit.",
            Self::AllocationFailed => "The bounded library page allocation failed.",
        })
    }
}

impl Error for PageError {}

// Dynamic field pages share the original four reservations. Legacy Page stays
// available until its UI owner switches consumers to the frozen packed API.
use crate::library_fields::{FieldId, FieldRegistry, MAX_FIELDS, projection::ProjectionStamp};
const FIELD_ARENA_BYTES: usize = MAX_PAGE_ROWS * crate::library_fields::projection::ROW_TEXT_BYTES;
const FIELD_INITIAL_ARENA_BYTES: usize = 16 * 1024;
const FIELD_OVERHEAD_BYTES: usize = crate::library_fields::projection::PAGE_OVERHEAD_BYTES;
// Charge joined text, segment text and accessibility text plus nested descriptors.
// Value boundaries add nested segment models; active and retiring models stay charged.
pub const UI_FIELD_BYTES: usize = 16 * 1024 * 1024;
pub const UI_FIELD_PAGE_BYTES: usize = MAX_PAGE_ROWS * (3 * 1664 + 33 * 192 + 128 * 64 + 256);

/// Shared labels/widths live in a separately charged immutable registry. This
/// small ordered descriptor contains only IDs; utility columns are always ahead
/// of Title and are not configurable field entries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldColumns {
    ids: [Option<FieldId>; MAX_FIELDS],
    len: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableColumn {
    Selection,
    Playing,
    Field(FieldId),
}
impl FieldColumns {
    pub fn from_registry(registry: &FieldRegistry) -> Result<Self, PageError> {
        // This is an admitted immutable registry, not an editor draft. Validate
        // the descriptor shape without cloning its mapping/labels/selectors.
        if registry.fields.is_empty()
            || registry.fields.len() > MAX_FIELDS
            || registry.fields[0].id != FieldId::TITLE
            || !registry.fields[0].songs
            || registry.fields.iter().enumerate().any(|(index, field)| {
                registry.fields[..index]
                    .iter()
                    .any(|old| old.id == field.id)
            })
        {
            return Err(PageError::RowLimit);
        }
        let mut result = Self {
            ids: [None; MAX_FIELDS],
            len: 0,
        };
        for field in registry.fields.iter().filter(|f| f.songs) {
            result.ids[result.len] = Some(field.id);
            result.len += 1;
        }
        if result.ids[0] != Some(FieldId::TITLE) {
            return Err(PageError::RowLimit);
        }
        Ok(result)
    }
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    pub fn fields(&self) -> impl ExactSizeIterator<Item = FieldId> + '_ {
        self.ids[..self.len].iter().map(|id| id.unwrap())
    }
    pub fn table_columns(&self) -> impl Iterator<Item = TableColumn> + '_ {
        [TableColumn::Selection, TableColumn::Playing]
            .into_iter()
            .chain(self.fields().map(TableColumn::Field))
    }
    pub fn text_budget(&self, index: usize) -> usize {
        if index >= self.len {
            0
        } else if index == 0 {
            384
        } else {
            (1152 / (self.len - 1)).min(192)
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct CellSpan {
    offset: u32,
    len: u16,
    /// Relative byte offset of an appended truncation glyph, never native text.
    marker: u16,
}
impl Default for CellSpan {
    fn default() -> Self { Self { offset: 0, len: 0, marker: u16::MAX } }
}
const _: () = assert!(size_of::<CellSpan>() == 8);
#[derive(Debug)]
pub struct FieldRow {
    id: TrackId,
    rank: u64,
    checked: bool,
    cells: [CellSpan; MAX_FIELDS],
}
impl FieldRow {
    pub fn id(&self) -> TrackId {
        self.id
    }
    pub fn rank(&self) -> u64 {
        self.rank
    }
    pub fn checked(&self) -> bool {
        self.checked
    }
}
const _: () = assert!(size_of::<FieldRow>() <= 384);
const _: () = assert!(
    FIELD_ARENA_BYTES + FIELD_INITIAL_ARENA_BYTES
        + MAX_PAGE_ROWS * size_of::<FieldRow>() + FIELD_OVERHEAD_BYTES
        <= PAGE_RESERVED_BYTES
);

#[derive(Debug)]
pub struct FieldPageBuilder {
    arena: Vec<u8>,
    rows: Vec<FieldRow>,
    columns: FieldColumns,
    reservation: Reservation,
}
impl PageBudget {
    pub fn reserve_fields(&self, columns: FieldColumns) -> Result<FieldPageBuilder, PageError> {
        {
            let mut state = self.lock();
            if state.metrics.used_slots >= MAX_PAGE_SLOTS {
                return Err(PageError::BudgetExhausted);
            }
            state.metrics.used_slots += 1;
            state.metrics.reserved_bytes += PAGE_RESERVED_BYTES;
            state.update_highs();
        }
        let mut reservation = Reservation {
            budget: self.clone(),
            string_bytes: 0,
            row_capacity_bytes: 0,
            external_payload_bytes: 0,
        };
        let mut rows = Vec::new();
        rows.try_reserve_exact(MAX_PAGE_ROWS)
            .map_err(|_| PageError::AllocationFailed)?;
        let arena = Vec::new();
        let row_bytes = rows.capacity() * size_of::<FieldRow>();
        if row_bytes + arena.capacity() + FIELD_OVERHEAD_BYTES > PAGE_RESERVED_BYTES {
            return Err(PageError::RowLimit);
        }
        reservation.row_capacity_bytes = row_bytes;
        {
            let mut state = self.lock();
            state.metrics.row_capacity_bytes += row_bytes;
            state.update_highs();
        }
        Ok(FieldPageBuilder {
            arena,
            rows,
            columns,
            reservation,
        })
    }
}
impl FieldPageBuilder {
    /// Keep short pages small. A single promotion retains the original text
    /// until its replacement is allocated and checked; both buffers fit the
    /// original page reservation. Allocation failure leaves every row intact.
    fn reserve_text(&mut self, additional: usize) -> Result<(), PageError> {
        let required = self.arena.len().checked_add(additional)
            .filter(|bytes| *bytes <= FIELD_ARENA_BYTES)
            .ok_or(PageError::RowLimit)?;
        if required <= self.arena.capacity() {
            return Ok(());
        }
        let target = if required <= FIELD_INITIAL_ARENA_BYTES {
            FIELD_INITIAL_ARENA_BYTES
        } else {
            FIELD_ARENA_BYTES
        };
        let mut replacement = Vec::new();
        replacement.try_reserve_exact(target)
            .map_err(|_| PageError::AllocationFailed)?;
        let peak = replacement.capacity().checked_add(self.arena.capacity())
            .and_then(|bytes| bytes.checked_add(self.reservation.row_capacity_bytes))
            .and_then(|bytes| bytes.checked_add(FIELD_OVERHEAD_BYTES))
            .and_then(|bytes| bytes.checked_add(self.reservation.external_payload_bytes))
            .ok_or(PageError::RowLimit)?;
        if replacement.capacity() > FIELD_ARENA_BYTES || peak > PAGE_RESERVED_BYTES {
            return Err(PageError::RowLimit);
        }
        replacement.extend_from_slice(&self.arena);
        self.arena = replacement;
        Ok(())
    }
    /// Borrow full values directly from bounded SQL rows. Only display prefixes
    /// enter the arena. No full key/value is returned as frontend authority.
    pub fn push(
        &mut self,
        id: TrackId,
        rank: u64,
        checked: bool,
        values: &[&str],
    ) -> Result<(), PageError> {
        self.push_display(id, rank, checked, values, &[])
    }
    /// Copy bounded display prefixes with their explicit generated-marker state.
    /// An empty marker list means full native text; literal ellipses are data.
    pub fn push_display(
        &mut self,
        id: TrackId,
        rank: u64,
        checked: bool,
        values: &[&str],
        markers: &[Option<usize>],
    ) -> Result<(), PageError> {
        if self.rows.len() == MAX_PAGE_ROWS || values.len() != self.columns.len
            || !markers.is_empty() && markers.len() != values.len()
            || markers.iter().zip(values).any(|(marker,text)| marker.is_some_and(|offset|
                text.get(offset..) != Some("…"))) {
            return Err(PageError::RowLimit);
        }
        // Upper bound the chosen UTF-8 prefixes before mutating rows or bytes.
        // Truncation may choose fewer bytes at a scalar boundary.
        let additional = values.iter().enumerate()
            .map(|(index, text)| text.len().min(self.columns.text_budget(index)))
            .sum();
        self.reserve_text(additional)?;
        let start = self.arena.len();
        let mut row = FieldRow {
            id,
            rank,
            checked,
            cells: [CellSpan::default(); MAX_FIELDS],
        };
        for (index, text) in values.iter().enumerate() {
            let budget = self.columns.text_budget(index);
            let truncated = text.len() > budget;
            let mut end = if truncated {
                budget.saturating_sub(3)
            } else {
                text.len()
            };
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            row.cells[index].offset = self.arena.len() as u32;
            self.arena.extend_from_slice(&text.as_bytes()[..end]);
            let marker = if truncated && budget >= 3 {
                self.arena.extend_from_slice("…".as_bytes());
                Some(end)
            } else if truncated { None } else { markers.get(index).copied().flatten() };
            row.cells[index].marker = marker.map_or(u16::MAX, |offset| offset as u16);
            row.cells[index].len = (self.arena.len() - row.cells[index].offset as usize) as u16;
        }
        let bytes = self.arena.len() - start;
        debug_assert!(bytes <= 1536 && self.arena.len() <= FIELD_ARENA_BYTES);
        self.rows.push(row);
        self.reservation.string_bytes += bytes;
        let mut state = self.reservation.budget.lock();
        state.metrics.actual_string_bytes += bytes;
        state.update_highs();
        Ok(())
    }
    pub fn len(&self) -> usize {
        self.rows.len()
    }
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
    pub fn columns(&self) -> &FieldColumns {
        &self.columns
    }
    pub fn capacity_bytes(&self) -> usize {
        self.arena.capacity()
            + self.rows.capacity() * size_of::<FieldRow>()
            + FIELD_OVERHEAD_BYTES
            + self.reservation.external_payload_bytes
    }
    pub fn finish(
        self,
        stamp: ProjectionStamp,
        start: u64,
        inspected: usize,
        next_start: Option<u64>,
    ) -> Arc<FieldPage> {
        Arc::new(FieldPage {
            arena: self.arena,
            rows: self.rows,
            columns: self.columns,
            stamp,
            start,
            inspected,
            next_start,
            reservation: self.reservation,
        })
    }
}
#[derive(Debug)]
pub struct FieldPage {
    arena: Vec<u8>,
    rows: Vec<FieldRow>,
    columns: FieldColumns,
    stamp: ProjectionStamp,
    start: u64,
    inspected: usize,
    next_start: Option<u64>,
    reservation: Reservation,
}
impl FieldPage {
    /// Reframe a validated complete dense span without copying rows or text.
    /// The caller owns the dense-rank/cursor proof. Shared observers prevent
    /// mutation and receive the original page back for ordinary assembly.
    /// Stamps, IDs, physical ranks, checks, cells and the charge stay intact.
    pub fn try_into_dense(mut self: Arc<Self>, start: u64) -> Result<Arc<Self>, Arc<Self>> {
        let Some(page) = Arc::get_mut(&mut self) else {
            return Err(self);
        };
        page.start = start;
        page.inspected = page.rows.len();
        page.next_start = None;
        Ok(self)
    }
    pub fn rows(&self) -> &[FieldRow] {
        &self.rows
    }
    pub fn columns(&self) -> &FieldColumns {
        &self.columns
    }
    pub fn stamp(&self) -> ProjectionStamp {
        self.stamp
    }
    pub fn start(&self) -> u64 {
        self.start
    }
    pub fn inspected(&self) -> usize {
        self.inspected
    }
    /// Some accompanies a full physical chunk even if it yielded no live rows.
    pub fn next_start(&self) -> Option<u64> {
        self.next_start
    }
    pub fn cell(&self, row: usize, column: usize) -> Option<&str> {
        if column >= self.columns.len {
            return None;
        }
        let span = self.rows.get(row)?.cells[column];
        std::str::from_utf8(
            &self.arena[span.offset as usize..span.offset as usize + span.len as usize],
        )
        .ok()
    }
    /// Generated marker position is carried independently of native value text.
    pub fn cell_marker(&self, row: usize, column: usize) -> Option<usize> {
        if column >= self.columns.len { return None; }
        let marker = self.rows.get(row)?.cells[column].marker;
        (marker != u16::MAX).then_some(marker as usize)
    }
    pub fn string_bytes(&self) -> usize {
        self.reservation.string_bytes
    }
    pub fn capacity_bytes(&self) -> usize {
        self.arena.capacity()
            + self.rows.capacity() * size_of::<FieldRow>()
            + FIELD_OVERHEAD_BYTES
            + self.reservation.external_payload_bytes
    }
    pub fn is_current(&self, stamp: ProjectionStamp) -> bool {
        self.stamp == stamp
    }
}

/// Sliding unaligned physical page starts. UI must first obtain current dense
/// rank proofs for collections; physical membership ordinals are not ranks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FieldWindow {
    pub first: u64,
}
impl FieldWindow {
    pub fn for_viewport(
        first: u64,
        visible: usize,
        resident: Option<Self>,
    ) -> Result<Self, PageError> {
        if visible > 240 {
            return Err(PageError::RowLimit);
        }
        let end = first
            .checked_add(visible as u64)
            .and_then(|v| v.checked_add(8))
            .ok_or(PageError::RowLimit)?;
        let fits = |start: u64| {
            first >= start.saturating_add(if start == 0 { 0 } else { 8 })
                && start.checked_add(256).is_some_and(|last| end <= last)
        };
        if let Some(window) = resident {
            if fits(window.first) {
                return Ok(window);
            }
            // Short viewport moves can keep one original 128-row page rather
            // than rebasing both pages to first-8. Require actual overlap with
            // the old window and complete padding in the adjacent window;
            // tall viewports and disjoint jumps retain the unaligned fallback.
            let overlaps = first < window.first.saturating_add(256) && end - 8 > window.first;
            let adjacent = if first < window.first.saturating_add(8) {
                window.first.checked_sub(MAX_PAGE_ROWS as u64)
            } else {
                window.first.checked_add(MAX_PAGE_ROWS as u64)
            };
            if overlaps
                && let Some(start) = adjacent.filter(|start| fits(*start))
            {
                return Ok(Self { first: start });
            }
        }
        let window = Self {
            first: first.saturating_sub(8),
        };
        window.second().ok_or(PageError::RowLimit)?;
        window.first.checked_add(256).ok_or(PageError::RowLimit)?;
        Ok(window)
    }
    pub fn second(self) -> Option<u64> {
        self.first.checked_add(128)
    }
    pub fn viewport_height(available: f32, row_height: f32) -> Result<f32, PageError> {
        if !available.is_finite() || available < 0.0 || !row_height.is_finite() || row_height < 28.0
        {
            return Err(PageError::RowLimit);
        }
        Ok(available.min(240.0 * row_height))
    }
}

/// Separate frontend text/cell/retiring-owner admission. Retain the Arc lease
/// through the last Slint/model owner; cloning an Arc does not free its charge.
#[derive(Debug, Clone, Default)]
pub struct FieldUiBudget {
    bytes: Arc<Mutex<usize>>,
}
#[derive(Debug)]
pub struct FieldUiLease {
    budget: FieldUiBudget,
    bytes: usize,
}
impl FieldUiBudget {
    pub fn used_bytes(&self) -> usize {
        *self.bytes.lock().unwrap_or_else(|p| p.into_inner())
    }
    pub fn reserve(&self, bytes: usize) -> Result<Arc<FieldUiLease>, PageError> {
        let mut used = self.bytes.lock().unwrap_or_else(|p| p.into_inner());
        if bytes > UI_FIELD_BYTES.saturating_sub(*used) {
            return Err(PageError::BudgetExhausted);
        }
        *used += bytes;
        Ok(Arc::new(FieldUiLease {
            budget: self.clone(),
            bytes,
        }))
    }
}
impl Drop for FieldUiLease {
    fn drop(&mut self) {
        *self.budget.bytes.lock().unwrap_or_else(|p| p.into_inner()) -= self.bytes;
    }
}

/// Cache terminal impossible layouts by complete stamp so scrolling to another
/// span cannot restart the same impossible projection. Do not record transient
/// reservation pressure. Scope/registry/display changes permit one new attempt.
#[derive(Clone, Copy, Debug, Default)]
pub struct FieldPageFailure {
    failed: Option<ProjectionStamp>,
}
impl FieldPageFailure {
    pub fn record(&mut self, stamp: ProjectionStamp, _start: u64) {
        self.failed = Some(stamp);
    }
    pub fn blocks(&self, stamp: ProjectionStamp, _start: u64) -> bool {
        self.failed == Some(stamp)
    }
    pub fn clear(&mut self) {
        self.failed = None;
    }
}

#[cfg(test)]
#[path = "../dev/tests/field_query_page.rs"]
mod field_query_page_tests;

#[cfg(test)]
#[path = "../dev/tests/field_page_memory.rs"]
mod field_page_memory_tests;
