// GPL-3.0-only. Bounded source viewport policy. No SQL, paths or Slint I/O.
use std::{
    cell::Cell,
    collections::VecDeque,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};
pub const PAGE_ROWS: usize = 32;
pub const PAGE_SLOTS: usize = 2;
pub const PAGE_RESERVATION: usize = 512 * 1024;
pub const CONFIRM_RESERVATION: usize = 16 * 1024;
pub const MAX_DISPLAY_SCALARS: usize = 512;
pub const MAX_ANCHORS: usize = 8;
pub const MAX_ROW_TEXT_BYTES: usize = 3072;

/// Reply, live/retiring UI and accessibility copies share the original slot.
/// Clone the lease for every retained projection; dropping a model isn't an ACK.
#[derive(Clone, Debug)]
pub struct PageLease {
    _slot: Arc<Slot>,
}
#[derive(Debug)]
struct Slot {
    used: Arc<AtomicUsize>,
}
impl Drop for Slot {
    fn drop(&mut self) {
        self.used.fetch_sub(1, Ordering::AcqRel);
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Catalog {
    pub incarnation: u64,
    pub membership: u64,
    pub count: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Forward,
    Backward,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cursor {
    pub rank: usize,
    pub id: i64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fetch {
    pub serial: u64,
    pub catalog: Catalog,
    pub cursor: Cursor,
    pub direction: Direction,
}
impl Fetch {
    /// The terminal boundary has no SQL upper-ID predicate. In particular, a
    /// real registration with ID i64::MAX must remain reachable from End.
    pub fn terminal_end(&self) -> bool {
        self.direction == Direction::Backward
            && self.cursor.rank == self.catalog.count
            && self.cursor.id == i64::MAX
    }
}
#[derive(Clone, Debug)]
pub struct Request {
    pub fetch: Fetch,
    pub lease: PageLease,
}
#[derive(Clone, Debug)]
pub struct SourceDisplay {
    pub id: i64,
    pub name: String,
    pub path: String,
    pub kind: String,
    pub details: String,
}
#[derive(Debug)]
pub struct Page {
    pub request: Fetch,
    pub first: usize,
    pub rows: Vec<SourceDisplay>,
    pub lease: PageLease,
    projections: Cell<usize>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Action {
    pub id: i64,
    pub catalog: Catalog,
    pub request: u64,
}

/// Two UI materializations per rich page fit its 192 KiB UI reservation.
/// Cached SharedStrings then share payload through rendering/accessibility.
pub struct SourceProjectionLease {
    page: Rc<Page>,
}
impl Page {
    pub fn reserve_projection(self: &Rc<Self>) -> Option<SourceProjectionLease> {
        if self.projections.get() >= 2 {
            return None;
        }
        self.projections.set(self.projections.get() + 1);
        Some(SourceProjectionLease { page: self.clone() })
    }
}
impl Drop for SourceProjectionLease {
    fn drop(&mut self) {
        self.page.projections.set(self.page.projections.get() - 1);
    }
}

pub struct SourceViewport {
    catalog: Catalog,
    pages: VecDeque<Rc<Page>>,
    anchors: VecDeque<(Cursor, Direction)>,
    used: Arc<AtomicUsize>,
    pending: Option<Fetch>,
    desired: usize,
    desired_range: std::ops::Range<usize>,
    next: u64,
}
impl SourceViewport {
    pub fn new(catalog: Catalog) -> Self {
        Self {
            catalog,
            pages: VecDeque::new(),
            anchors: VecDeque::new(),
            used: Arc::new(AtomicUsize::new(0)),
            pending: None,
            desired: 0,
            desired_range: 0..0,
            next: 0,
        }
    }
    pub fn catalog(&self) -> Catalog {
        self.catalog
    }
    /// Status/member-count changes replace rich text without invalidating the
    /// registration catalog or its bounded directional cursor anchors.
    pub fn refresh_data(&mut self) {
        self.pages.clear();
    }
    /// Geometry retires rich rows and scalar scroll anchors, while the original
    /// in-flight request and its reservation remain until its actual response.
    pub fn reset_geometry(&mut self) {
        self.pages.clear();
        self.anchors.clear();
    }
    pub fn reserved_bytes(&self) -> usize {
        self.used.load(Ordering::Acquire) * PAGE_RESERVATION
    }
    pub fn pending(&self) -> bool {
        self.pending.is_some()
    }
    pub fn pages(&self) -> impl Iterator<Item = &Rc<Page>> {
        self.pages.iter()
    }
    /// Status changes keep membership authority. A mutation invalidates old row
    /// actions, retains a surviving anchor ID, and requires indexed rank lookup.
    pub fn replace_catalog(&mut self, catalog: Catalog) -> Option<i64> {
        if self.catalog == catalog {
            return None;
        }
        let survivor = self
            .pages
            .iter()
            .flat_map(|p| p.rows.iter())
            .next()
            .map(|r| r.id);
        self.catalog = catalog;
        self.pages.clear();
        self.anchors.clear();
        // The in-flight request and its lease remain until its actual reply.
        self.desired = self.desired.min(catalog.count.saturating_sub(1));
        self.desired_range =
            self.desired_range.start.min(catalog.count)..self.desired_range.end.min(catalog.count);
        survivor
    }
    pub fn demand(&mut self, first: usize, visible: usize) -> std::ops::Range<usize> {
        self.desired = first.min(self.catalog.count.saturating_sub(1));
        let start = self.desired.saturating_sub(4);
        self.desired_range = start
            ..start
                .saturating_add(visible.saturating_add(8).min(64))
                .min(self.catalog.count);
        self.desired_range.clone()
    }
    pub fn loaded(&self, rank: usize) -> bool {
        self.pages.iter().any(|p| {
            p.request.catalog == self.catalog && rank >= p.first && rank < p.first + p.rows.len()
        })
    }
    /// Call once per event-loop turn. Far traversal yields after every 32 rows;
    /// demand changes coalesce while one original request is outstanding.
    pub fn next_request(&mut self) -> Option<Request> {
        if self.pending.is_some() || self.catalog.count == 0 {
            return None;
        }
        // A desired interval can straddle three old physical pages. Align new
        // rich windows with the desired interval itself, using an exact scalar
        // cursor extracted from a bounded traversal page before replacing it.
        let window_start = (self.desired_range.start..self.desired_range.end)
            .step_by(PAGE_ROWS)
            .find(|&start| {
                (start..(start + PAGE_ROWS).min(self.desired_range.end))
                    .any(|rank| !self.loaded(rank))
            })?;
        let window_end = (window_start + PAGE_ROWS).min(self.desired_range.end);
        let forward = if window_start == 0 {
            Some(Cursor { rank: 0, id: 0 })
        } else {
            self.pages
                .iter()
                .find_map(|p| {
                    p.rows
                        .get(window_start.wrapping_sub(1).wrapping_sub(p.first))
                        .map(|r| Cursor {
                            rank: window_start,
                            id: r.id,
                        })
                })
                .or_else(|| {
                    self.anchors
                        .iter()
                        .find(|(c, d)| c.rank == window_start && *d == Direction::Forward)
                        .map(|(c, _)| *c)
                })
        };
        let backward = if window_end == self.catalog.count {
            Some(Cursor {
                rank: window_end,
                id: i64::MAX,
            })
        } else {
            self.pages
                .iter()
                .find_map(|p| {
                    p.rows
                        .get(window_end.wrapping_sub(p.first))
                        .map(|r| Cursor {
                            rank: window_end,
                            id: r.id,
                        })
                })
                .or_else(|| {
                    self.anchors
                        .iter()
                        .find(|(c, d)| c.rank == window_end && *d == Direction::Backward)
                        .map(|(c, _)| *c)
                })
        };
        let (cursor, direction) = if let Some(cursor) = forward {
            (cursor, Direction::Forward)
        } else if let Some(cursor) = backward {
            (cursor, Direction::Backward)
        } else {
            self.anchors
                .iter()
                .copied()
                .chain([
                    (Cursor { rank: 0, id: 0 }, Direction::Forward),
                    (
                        Cursor {
                            rank: self.catalog.count,
                            id: i64::MAX,
                        },
                        Direction::Backward,
                    ),
                ])
                .filter(|(c, d)| match d {
                    Direction::Forward => c.rank <= window_start,
                    Direction::Backward => c.rank > window_start,
                })
                .min_by_key(|(c, _)| c.rank.abs_diff(window_start))
                .unwrap()
        };
        // Keep the richer requested coverage; an old focus page may be only a
        // small overlap of the newly aligned window. Cursor scalars are captured
        // above, so retiring a traversal page cannot lose navigation authority.
        while self.pages.len() > 1 {
            let victim = self
                .pages
                .iter()
                .enumerate()
                .min_by_key(|(_, p)| {
                    let start = p.first.max(self.desired_range.start);
                    let end = (p.first + p.rows.len()).min(self.desired_range.end);
                    end.saturating_sub(start)
                })
                .map(|(i, _)| i)
                .unwrap();
            self.pages.remove(victim);
        }
        if self.used.load(Ordering::Acquire) >= PAGE_SLOTS {
            return None;
        }
        self.next = self.next.checked_add(1)?;
        let fetch = Fetch {
            serial: self.next,
            catalog: self.catalog,
            cursor,
            direction,
        };
        self.used.fetch_add(1, Ordering::AcqRel);
        let lease = PageLease {
            _slot: Arc::new(Slot {
                used: self.used.clone(),
            }),
        };
        self.pending = Some(fetch);
        Some(Request { fetch, lease })
    }
    pub fn failed(&mut self, request: Request) -> bool {
        if self.pending != Some(request.fetch) {
            return false;
        }
        self.pending = None;
        true
    }
    /// The worker reserves before reading, returns <=32 bounded display rows,
    /// and returns first rank from indexed traversal (never OFFSET).
    pub fn complete(&mut self, request: Request, first: usize, rows: Vec<SourceDisplay>) -> bool {
        if self.pending != Some(request.fetch) {
            return false;
        }
        self.pending = None;
        if request.fetch.catalog != self.catalog
            || rows.len() > PAGE_ROWS
            || rows.capacity() > PAGE_ROWS
            || rows.is_empty()
            || first
                .checked_add(rows.len())
                .is_none_or(|n| n > self.catalog.count)
            || rows.iter().any(|r| {
                r.id <= 0
                    || r.name.capacity()
                        + r.path.capacity()
                        + r.kind.capacity()
                        + r.details.capacity()
                        > MAX_ROW_TEXT_BYTES
                    || [&r.name, &r.path, &r.kind, &r.details]
                        .iter()
                        .any(|s| s.chars().count() > MAX_DISPLAY_SCALARS + 1)
            })
            || rows.windows(2).any(|w| w[0].id >= w[1].id)
        {
            return false;
        }
        // Verify rank/cursor progress before caching a navigation anchor.
        let valid = match request.fetch.direction {
            Direction::Forward => {
                first == request.fetch.cursor.rank && rows[0].id > request.fetch.cursor.id
            }
            Direction::Backward => {
                first + rows.len() == request.fetch.cursor.rank
                    && (request.fetch.terminal_end()
                        || rows.last().unwrap().id < request.fetch.cursor.id)
            }
        };
        if !valid {
            return false;
        }
        let before = Cursor {
            rank: first,
            id: rows[0].id,
        };
        let after = Cursor {
            rank: first + rows.len(),
            id: rows.last().unwrap().id,
        };
        // Before points to an exclusive backward cursor; after to forward.
        for a in [(before, Direction::Backward), (after, Direction::Forward)] {
            self.anchors.retain(|v| v != &a);
            self.anchors.push_back(a);
            if self.anchors.len() > MAX_ANCHORS {
                self.anchors.pop_front();
            }
        }
        self.pages.push_back(Rc::new(Page {
            request: request.fetch,
            first,
            rows,
            lease: request.lease,
            projections: Cell::new(0),
        }));
        true
    }
    pub fn accepts(&self, action: Action) -> bool {
        action.catalog == self.catalog
            && self.pages.iter().any(|p| {
                p.request.serial == action.request
                    && p.request.catalog == action.catalog
                    && p.rows.iter().any(|r| r.id == action.id)
            })
    }
}
/// Bound before allocating; visible and accessible text must use this same value.
pub fn display_text(value: &str) -> String {
    shorten(value, MAX_DISPLAY_SCALARS)
}
fn shorten(value: &str, scalars: usize) -> String {
    let end = value.char_indices().nth(scalars).map(|(i, _)| i);
    match end {
        Some(end) => {
            let mut out = String::with_capacity(end + 3);
            out.push_str(&value[..end]);
            out.push('…');
            out
        }
        None => value.to_owned(),
    }
}

/// Call only after obtaining Request.lease, before materializing reply text.
/// The scalar split permits worst-case four-byte Unicode within 96 KiB/page.
pub fn project_source(id: i64, name: &str, path: &str, kind: &str, details: &str) -> SourceDisplay {
    SourceDisplay {
        id,
        name: shorten(name, 128),
        path: shorten(path, 512),
        kind: shorten(kind, 16),
        details: shorten(details, 96),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn catalog(n: usize) -> Catalog {
        Catalog {
            incarnation: 1,
            membership: 1,
            count: n,
        }
    }
    fn reply(v: &mut SourceViewport, r: Request) {
        let (first, end) = match r.fetch.direction {
            Direction::Forward => (
                r.fetch.cursor.rank,
                (r.fetch.cursor.rank + 32).min(r.fetch.catalog.count),
            ),
            Direction::Backward => (r.fetch.cursor.rank.saturating_sub(32), r.fetch.cursor.rank),
        };
        let rows = (first..end)
            .map(|i| SourceDisplay {
                id: i as i64 + 1,
                name: String::new(),
                path: String::new(),
                kind: String::new(),
                details: String::new(),
            })
            .collect();
        assert!(v.complete(r, first, rows));
    }
    #[test]
    fn empty_extent_and_bounded_full_reverse_far_traversal() {
        let mut empty = SourceViewport::new(catalog(0));
        assert_eq!(empty.demand(0, 10), 0..0);
        assert!(empty.next_request().is_none());
        for count in [1, 65, 1024] {
            let mut v = SourceViewport::new(catalog(count));
            for rank in (0..count)
                .chain((0..count).rev())
                .chain([count / 2, 0, count - 1])
            {
                assert!(v.demand(rank, 12).len() <= 20);
                let mut turns = 0;
                while !v.loaded(rank) {
                    let r = v.next_request().expect("slot released");
                    assert!(v.next_request().is_none());
                    reply(&mut v, r);
                    turns += 1;
                    assert!(turns <= count.div_ceil(32) + 2);
                }
                assert!(v.pages.len() <= 2);
                assert!(v.anchors.len() <= 8);
                assert!(v.reserved_bytes() <= 2 * PAGE_RESERVATION);
            }
        }
    }
    #[test]
    fn retiring_clones_block_slot_reuse_and_mutations_reject_actions() {
        let mut v = SourceViewport::new(catalog(65));
        v.demand(0, 10);
        let r = v.next_request().unwrap();
        reply(&mut v, r);
        let held = v.pages().next().unwrap().clone();
        let action = Action {
            id: 1,
            catalog: catalog(65),
            request: held.request.serial,
        };
        assert!(v.accepts(action));
        v.demand(40, 10);
        let r = v.next_request().unwrap();
        reply(&mut v, r);
        let held2 = v.pages().last().unwrap().clone();
        v.demand(64, 10);
        assert!(v.next_request().is_none());
        drop(held);
        assert!(v.next_request().is_some()); // original request remains until failed/reply
        assert_eq!(
            v.replace_catalog(Catalog {
                membership: 2,
                ..catalog(64)
            }),
            Some(33)
        );
        assert!(!v.accepts(action));
        assert!(v.reserved_bytes() <= 2 * PAGE_RESERVATION);
        drop(held2);
    }
    #[test]
    fn viewport_prefetches_missing_visible_rows_after_loaded_focus() {
        let mut v = SourceViewport::new(catalog(65));
        v.demand(28, 12);
        let r = v.next_request().unwrap();
        reply(&mut v, r);
        assert!(v.loaded(28));
        let r = v.next_request().expect("visible tail requests second page");
        reply(&mut v, r);
        assert!(v.loaded(39));
        let row = project_source(
            1,
            &"𐀀".repeat(600),
            &"𐀀".repeat(600),
            "Folder",
            &"𐀀".repeat(600),
        );
        assert!(
            row.name.capacity()
                + row.path.capacity()
                + row.kind.capacity()
                + row.details.capacity()
                <= MAX_ROW_TEXT_BYTES
        );
    }
    #[test]
    fn seam_and_large_viewports_drain_all_declared_coverage_without_replacement_loops() {
        for count in [128usize, 1024] {
            let mut v = SourceViewport::new(catalog(count));
            for visible in [32, 56, 64] {
                for first in [31, 63, 95, count - 1, count / 2, 32, 0, 31]
                    .into_iter()
                    .chain([count - 2, 63, 1])
                {
                    let range = v.demand(first, visible);
                    let mut turns = 0;
                    while let Some(request) = v.next_request() {
                        reply(&mut v, request);
                        turns += 1;
                        assert!(
                            turns <= count.div_ceil(32) + 8,
                            "did not converge: {count}/{first}/{visible}"
                        );
                        assert!(v.reserved_bytes() <= PAGE_SLOTS * PAGE_RESERVATION);
                    }
                    assert!(
                        range.clone().all(|rank| v.loaded(rank)),
                        "incomplete {count}/{first}/{visible}: {range:?}"
                    );
                    assert!(v.next_request().is_none());
                    assert!(v.pages.len() <= 2);
                }
            }
        }
    }
    #[test]
    fn terminal_end_includes_largest_valid_source_identity() {
        let mut v = SourceViewport::new(catalog(65));
        v.demand(64, 1);
        let request = v.next_request().unwrap();
        assert!(request.fetch.terminal_end());
        let rows = (33..65)
            .map(|i| {
                project_source(
                    if i == 64 { i64::MAX } else { i as i64 + 1 },
                    "",
                    "",
                    "",
                    "",
                )
            })
            .collect();
        assert!(v.complete(request, 33, rows));
        assert!(v.loaded(64));
    }
    #[test]
    fn ui_projection_clones_stay_charged_until_actual_release_and_worker_request_is_send() {
        fn assert_send<T: Send>() {}
        assert_send::<Request>();
        let mut v = SourceViewport::new(catalog(1));
        v.demand(0, 1);
        let r = v.next_request().unwrap();
        reply(&mut v, r);
        let page = v.pages().next().unwrap().clone();
        let a = page.reserve_projection().unwrap();
        let b = page.reserve_projection().unwrap();
        assert!(page.reserve_projection().is_none());
        drop(a);
        assert!(page.reserve_projection().is_some());
        drop(b);
    }
    #[test]
    fn status_identity_and_unicode_display_projection() {
        let mut v = SourceViewport::new(catalog(1));
        v.demand(0, 1);
        let r = v.next_request().unwrap();
        reply(&mut v, r);
        assert_eq!(v.replace_catalog(catalog(1)), None);
        assert!(v.loaded(0));
        let text = display_text(&"音".repeat(600));
        assert_eq!(text.chars().count(), 513);
        assert!(text.ends_with('…'));
    }
}
