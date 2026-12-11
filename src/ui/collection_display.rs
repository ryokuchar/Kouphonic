//! Bounded asynchronous display order. Physical membership cursors never become
//! dense model indexes. These drivers emit requests; only Application polls SQL.
use kouphonic::{
    application::{CollectionLease, CollectionRow},
    collections::{CollectionId, PlaylistId, selection::MemberOrder},
    page::{MAX_PAGE_ROWS, Page, PageBudget, PageBuilder, PageStamp},
    worker::collections::{
        Request,
        selection::{self, ScopeStamp},
    },
};
use std::sync::Arc;

pub struct DensePage {
    pub stamp: ScopeStamp,
    pub page: Arc<Page>,
    /// SQL ordinal (Stored physical; Sorted rank) and exact checkbox projection.
    #[cfg(test)]
    pub positions: Vec<(u64, bool)>,
}
#[derive(Clone, Copy)]
struct Anchor {
    rank: u64,
    physical: u64,
}
struct Assembly {
    target: u64,
    cursor: u64,
    builder: Option<PageBuilder>,
    positions: Vec<(u64, bool)>,
}
enum Phase {
    Prepare,
    Idle,
    Seek {
        target: u64,
        after: Option<u64>,
        rank: u64,
    },
    Load(Assembly),
}
#[derive(Clone, Copy)]
enum PendingKind {
    Prepare,
    Seek,
    Rich,
}
#[derive(Clone, Copy)]
struct Pending {
    local: u64,
    epoch: u64,
    stamp: ScopeStamp,
    kind: PendingKind,
}

pub struct DenseDisplay {
    budget: PageBudget,
    scope: Option<ScopeStamp>,
    order: MemberOrder,
    count: Option<u64>,
    targets: [u64; 2],
    pages: Vec<DensePage>,
    anchors: Vec<Anchor>,
    phase: Phase,
    pending: Option<Pending>,
    serial: u64,
    epoch: u64,
    revision: u64,
    error: Option<Arc<str>>,
}
impl DenseDisplay {
    pub fn new(budget: PageBudget) -> Self {
        Self {
            budget,
            scope: None,
            order: MemberOrder::Stored,
            count: None,
            targets: [0, MAX_PAGE_ROWS as u64],
            pages: Vec::with_capacity(2),
            anchors: Vec::with_capacity(2),
            phase: Phase::Idle,
            pending: None,
            serial: 0,
            epoch: 0,
            revision: 0,
            error: None,
        }
    }
    pub fn bind(&mut self, stamp: ScopeStamp, order: MemberOrder) {
        self.epoch = self
            .epoch
            .checked_add(1)
            .expect("display incarnation exhausted");
        self.scope = Some(stamp);
        self.order = order;
        self.count = None;
        self.pages.clear();
        self.anchors.clear();
        self.phase = Phase::Prepare;
        self.error = None;
        self.changed();
        // A previous in-flight request is still consumed by exact local ID. Its
        // epoch prevents publication and no replacement is emitted before that.
    }
    pub fn clear(&mut self) {
        self.epoch = self
            .epoch
            .checked_add(1)
            .expect("display incarnation exhausted");
        self.scope = None;
        self.count = None;
        self.pages.clear();
        self.anchors.clear();
        self.phase = Phase::Idle;
        self.error = None;
        self.changed();
    }
    pub fn viewport(&mut self, offsets: [u64; 2]) {
        let mut offsets = offsets.map(|n| n / MAX_PAGE_ROWS as u64 * MAX_PAGE_ROWS as u64);
        offsets.sort_unstable();
        if self.targets == offsets {
            return;
        }
        self.targets = offsets;
        self.pages.retain(|p| offsets.contains(&p.page.offset()));
        if let Phase::Seek { target, .. } = self.phase
            && !offsets.contains(&target)
        {
            self.phase = Phase::Idle;
        }
        if let Phase::Load(ref assembly) = self.phase
            && !offsets.contains(&assembly.target)
        {
            self.phase = Phase::Idle;
        }
        self.changed();
    }
    pub fn count(&self) -> Option<u64> {
        self.count
    }
    pub fn pages(&self) -> &[DensePage] {
        &self.pages
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
    #[cfg(test)]
    pub fn busy(&self) -> bool {
        self.scope.is_some()
            && self.error.is_none()
            && (self.pending.is_some()
                || self.count.is_none()
                || self.targets.iter().any(|target| {
                    self.count.is_some_and(|count| *target < count)
                        && !self.pages.iter().any(|p| p.page.offset() == *target)
                }))
    }
    fn changed(&mut self) {
        self.revision = self
            .revision
            .checked_add(1)
            .expect("display publication exhausted");
    }
    fn fail(&mut self, message: &str) -> Result<(), &'static str> {
        self.error = Some(message.into());
        self.phase = Phase::Idle;
        Err("Invalid or stale display response")
    }
    fn anchor(&mut self, rank: u64, physical: u64) {
        self.anchors.retain(|a| a.rank != rank);
        if self.anchors.len() == 2 {
            self.anchors.remove(0);
        }
        self.anchors.push(Anchor { rank, physical });
    }
    fn start_load(&mut self, target: u64, physical: u64) {
        self.anchor(target, physical);
        self.phase = Phase::Load(Assembly {
            target,
            cursor: physical,
            builder: None,
            positions: Vec::with_capacity(MAX_PAGE_ROWS),
        });
    }
    fn issue(&mut self, kind: PendingKind, request: selection::Request) -> Option<(u64, Request)> {
        let stamp = self.scope?;
        self.serial = self.serial.checked_add(1)?;
        self.pending = Some(Pending {
            local: self.serial,
            epoch: self.epoch,
            stamp,
            kind,
        });
        Some((self.serial, Request::Selection(request)))
    }
    pub fn next(&mut self) -> Option<(u64, Request)> {
        if self.pending.is_some() || self.error.is_some() {
            return None;
        }
        let scope = self.scope?;
        if matches!(self.phase, Phase::Idle) {
            let target = self.targets.iter().copied().find(|n| {
                self.count.is_some_and(|count| *n < count)
                    && !self.pages.iter().any(|p| p.page.offset() == *n)
            })?;
            // Retire an evicted output before asking the shared four-slot
            // projection budget for assembly/incoming ownership.
            self.pages
                .retain(|p| self.targets.contains(&p.page.offset()));
            if self.order == MemberOrder::Sorted {
                self.start_load(target, target);
            } else {
                let anchor = self
                    .anchors
                    .iter()
                    .filter(|a| a.rank <= target)
                    .max_by_key(|a| a.rank)
                    .copied()
                    .unwrap_or(Anchor {
                        rank: 0,
                        physical: 0,
                    });
                if anchor.rank == target {
                    self.start_load(target, anchor.physical);
                } else {
                    self.phase = Phase::Seek {
                        target,
                        after: anchor.physical.checked_sub(1),
                        rank: anchor.rank,
                    };
                }
            }
        }
        match &mut self.phase {
            Phase::Prepare => self.issue(
                PendingKind::Prepare,
                selection::Request::BuildScope(scope.token),
            ),
            Phase::Seek { after, .. } => {
                let after = *after;
                self.issue(
                    PendingKind::Seek,
                    selection::Request::ScopePage {
                        token: scope.token,
                        after,
                    },
                )
            }
            Phase::Load(assembly) => {
                if assembly.builder.is_none() {
                    assembly.builder = self.budget.reserve().ok();
                    assembly.builder.as_ref()?;
                }
                let start = assembly.cursor;
                self.issue(
                    PendingKind::Rich,
                    selection::Request::RichPage {
                        token: scope.token,
                        start,
                    },
                )
            }
            Phase::Idle => None,
        }
    }
    pub fn not_admitted(&mut self, local: u64) -> bool {
        if self.pending.is_some_and(|p| p.local == local) {
            self.pending = None;
            true
        } else {
            false
        }
    }
    fn take(&mut self, local: u64) -> Result<Option<Pending>, &'static str> {
        let Some(p) = self.pending else {
            return Err("No display request is pending");
        };
        if p.local != local {
            return Err("Display response ticket does not match");
        };
        self.pending = None;
        Ok((p.epoch == self.epoch && self.scope == Some(p.stamp)).then_some(p))
    }
    /// Consume the original reply even when obsolete; only a current failure
    /// authorizes presentation. A protocol mismatch remains a distinct error.
    pub fn failed(&mut self, local: u64, message: &str) -> Result<bool, &'static str> {
        let current = self.take(local)?.is_some();
        if current {
            self.error = Some(message.chars().take(2048).collect::<String>().into());
            self.phase = Phase::Idle;
        }
        Ok(current)
    }
    pub fn accept_selection(
        &mut self,
        local: u64,
        response: &selection::Response,
    ) -> Result<(), &'static str> {
        let Some(pending) = self.take(local)? else {
            return Ok(());
        };
        match (pending.kind, response) {
            (PendingKind::Prepare, selection::Response::Progress(progress)) => {
                if progress.complete {
                    self.count = Some(progress.rows);
                    self.phase = Phase::Idle;
                    self.changed();
                }
                Ok(())
            }
            (PendingKind::Seek, selection::Response::Page(page)) => {
                let Phase::Seek {
                    target,
                    after,
                    rank,
                } = &mut self.phase
                else {
                    return Ok(());
                };
                let mut previous = *after;
                let mut found = None;
                for (seen, row) in page.rows().enumerate() {
                    if seen == MAX_PAGE_ROWS || previous.is_some_and(|p| row.ordinal() <= p) {
                        return self.fail("Stored display cursor did not advance.");
                    };
                    previous = Some(row.ordinal());
                    if *rank == *target {
                        found = Some((*target, row.ordinal()));
                        break;
                    }
                    *rank = rank.checked_add(1).ok_or("Display rank exhausted")?;
                }
                if let Some((target, physical)) = found {
                    self.start_load(target, physical);
                    return Ok(());
                }
                if let Some(next) = page.next_after() {
                    if after.is_some_and(|old| next <= old) {
                        return self.fail("Stored display continuation did not advance.");
                    };
                    *after = Some(next);
                    Ok(())
                } else {
                    self.fail("Stored display ended before its exact dense count.")
                }
            }
            _ => self.fail("Unexpected display response."),
        }
    }
    pub fn accept_rich(
        &mut self,
        local: u64,
        stamp: ScopeStamp,
        page: &Page,
        positions: &[(u64, bool)],
        next_start: Option<u64>,
        inspected: usize,
    ) -> Result<(), &'static str> {
        let Some(pending) = self.take(local)? else {
            return Ok(());
        };
        if !matches!(pending.kind, PendingKind::Rich)
            || pending.stamp != stamp
            || positions.len() != page.rows().len()
            || positions.len() > MAX_PAGE_ROWS
            || inspected > MAX_PAGE_ROWS
            || positions.len() > inspected
            || page.stamp()
                != (PageStamp {
                    query_generation: stamp.token.query_epoch(),
                    db_generation: stamp.library_revision,
                })
        {
            return self.fail("Rich display authority or size does not match.");
        }
        let Phase::Load(assembly) = &mut self.phase else {
            return Ok(());
        };
        let expected = self
            .count
            .unwrap_or(0)
            .saturating_sub(assembly.target)
            .min(MAX_PAGE_ROWS as u64) as usize;
        let remaining = expected.saturating_sub(assembly.positions.len());
        let take = remaining.min(page.rows().len());
        if positions.windows(2).any(|p| p[0].0 >= p[1].0)
            || positions.first().is_some_and(|p| p.0 < assembly.cursor)
            || next_start
                .is_some_and(|n| n <= assembly.cursor || positions.last().is_some_and(|p| n <= p.0))
        {
            return self.fail("Rich physical continuation did not advance.");
        }
        let builder = assembly
            .builder
            .as_mut()
            .ok_or("No reserved display assembly")?;
        for (row, position) in page.rows().iter().zip(positions).take(take) {
            builder
                .push_projection_with_date(
                    row.id(),
                    row.title(),
                    row.artist(),
                    row.album(),
                    row.date(),
                )
                .map_err(|_| "Display page exceeds admitted projection")?;
            assembly.positions.push(*position);
        }
        if assembly.positions.len() == expected {
            let target = assembly.target;
            let following = positions.get(take).map(|p| p.0).or(next_start);
            let builder = assembly.builder.take().unwrap();
            #[cfg(test)]
            let positions = std::mem::take(&mut assembly.positions);
            let page = builder.finish_at(
                PageStamp {
                    query_generation: stamp.token.query_epoch(),
                    db_generation: stamp.library_revision,
                },
                target,
            );
            self.pages.retain(|p| p.page.offset() != target);
            if self.pages.len() == 2 {
                self.pages.remove(0);
            }
            self.pages.push(DensePage {
                stamp,
                page,
                #[cfg(test)]
                positions,
            });
            self.pages.sort_by_key(|p| p.page.offset());
            self.phase = Phase::Idle;
            if let Some(physical) = following {
                self.anchor(target + expected as u64, physical);
            }
            self.changed();
            Ok(())
        } else if let Some(next) = next_start {
            assembly.cursor = next;
            Ok(())
        } else {
            self.fail("Rich display ended before its exact dense count.")
        }
    }
}

pub struct CatalogPage {
    pub revision: u64,
    pub index: u64,
    pub after: Option<PlaylistId>,
    pub next_after: Option<PlaylistId>,
    pub rows: Vec<CollectionRow>,
    /// Retain the same byte admission for all cloned catalog strings.
    pub lease: Option<CollectionLease>,
}
#[derive(Clone, Copy)]
struct CatalogCursor {
    index: u64,
    after: Option<PlaylistId>,
}
#[derive(Clone, Copy)]
struct CatalogPending {
    local: u64,
    epoch: u64,
    cursor: CatalogCursor,
}
pub struct CatalogPager {
    retained_hidden: bool,
    page: Option<CatalogPage>,
    revision: Option<u64>,
    previous: Option<CatalogCursor>,
    suspended: Option<CatalogCursor>,
    desired: Option<u64>,
    cursor: CatalogCursor,
    pending: Option<CatalogPending>,
    serial: u64,
    epoch: u64,
    publication: u64,
    count_publication: u64,
    error: Option<Arc<str>>,
}
impl Default for CatalogPager {
    fn default() -> Self {
        Self {
            retained_hidden: false,
            page: None,
            revision: None,
            previous: None,
            suspended: None,
            desired: Some(0),
            cursor: CatalogCursor {
                index: 0,
                after: None,
            },
            pending: None,
            serial: 0,
            epoch: 0,
            publication: 0,
            count_publication: 0,
            error: None,
        }
    }
}
impl CatalogPager {
    pub fn reset(&mut self, revision: Option<u64>) {
        self.retained_hidden = false;
        self.epoch = self
            .epoch
            .checked_add(1)
            .expect("catalog incarnation exhausted");
        self.page = None;
        self.revision = revision;
        self.previous = None;
        self.suspended = None;
        self.desired = Some(0);
        self.cursor = CatalogCursor {
            index: 0,
            after: None,
        };
        self.error = None;
        self.publication = self
            .publication
            .checked_add(1)
            .expect("catalog publication exhausted");
    }
    pub fn clear(&mut self) {
        self.reset(None);
        self.desired = None;
    }
    /// Release hidden strings/lease while retaining only current/prior keyset
    /// anchors. Any already-issued completion is still drained by its local ID.
    pub fn suspend_projection(&mut self) {
        self.retained_hidden = false;
        self.epoch = self
            .epoch
            .checked_add(1)
            .expect("catalog incarnation exhausted");
        if let Some(page) = self.page.take() {
            self.suspended = Some(CatalogCursor {
                index: page.index,
                after: page.after,
            });
        }
        self.desired = None;
        self.publication = self
            .publication
            .checked_add(1)
            .expect("catalog publication exhausted");
    }
    /// Hide one original charged page. Composition must evict it before
    /// competing shared-slot admission; this is never a separate cache arena.
    #[cfg(test)]
    pub fn suspend_retained_projection(&mut self) {
        if self.retained_hidden {
            return;
        }
        self.epoch = self
            .epoch
            .checked_add(1)
            .expect("catalog incarnation exhausted");
        if let Some(page) = &self.page {
            self.suspended = Some(CatalogCursor {
                index: page.index,
                after: page.after,
            });
        }
        self.retained_hidden = true;
        self.desired = None;
        self.publication = self
            .publication
            .checked_add(1)
            .expect("catalog publication exhausted");
    }
    pub fn evict_suspended_projection(&mut self) {
        if self.retained_hidden {
            self.page = None;
        }
    }
    /// True means the exact original shared revision was reused. False means
    /// normal refetch is scheduled (or no retained suspension was present).
    /// A row-content similarity cannot authorize a different catalog receipt.
    #[cfg(test)]
    pub fn resume_retained(&mut self, revision: u64, library_revision: u64) -> bool {
        if !self.retained_hidden {
            return false;
        }
        if self.revision != Some(revision)
            || self.page.as_ref().is_some_and(|page| {
                page.rows
                    .iter()
                    .any(|row| row.stamp.library_revision != library_revision)
            })
        {
            self.reset(Some(revision));
            return false;
        }
        self.retained_hidden = false;
        if self.page.is_some() {
            self.suspended = None;
            self.publication = self
                .publication
                .checked_add(1)
                .expect("catalog publication exhausted");
            true
        } else {
            self.resume_current();
            false
        }
    }
    /// Refetch the exact prior page on Back; never retain an all-page history.
    pub fn resume_current(&mut self) -> bool {
        // This compatibility API carries no revision proof: refetch rather
        // than expose a retained page without resume_retained's exact receipt.
        if self.retained_hidden {
            self.evict_suspended_projection();
            self.retained_hidden = false;
        }
        if self.page.is_some() || self.desired.is_some() {
            return false;
        }
        let cursor = self.suspended.unwrap_or(CatalogCursor {
            index: 0,
            after: None,
        });
        self.cursor = cursor;
        self.desired = Some(cursor.index);
        self.error = None;
        true
    }
    pub fn page(&self) -> Option<&CatalogPage> {
        (!self.retained_hidden)
            .then_some(self.page.as_ref())
            .flatten()
    }
    pub fn count_publication(&self) -> u64 {
        self.count_publication
    }
    pub fn publication(&self) -> u64 {
        self.publication
    }
    pub fn incarnation(&self) -> u64 {
        self.epoch
    }
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
    pub fn busy(&self) -> bool {
        !self.retained_hidden && (self.pending.is_some() || self.desired.is_some())
    }
    pub fn previous_enabled(&self) -> bool {
        !self.retained_hidden
            && !self.busy()
            && self.page.as_ref().is_some_and(|p| p.index > 0)
            && self.error.is_none()
    }
    pub fn next_enabled(&self) -> bool {
        !self.retained_hidden
            && !self.busy()
            && self.page.as_ref().is_some_and(|p| p.next_after.is_some())
            && self.error.is_none()
    }
    pub fn next_page(&mut self) -> bool {
        if !self.next_enabled() {
            return false;
        }
        let page = self.page.as_ref().unwrap();
        self.previous = Some(CatalogCursor {
            index: page.index,
            after: page.after,
        });
        self.desired = Some(page.index + 1);
        self.cursor = CatalogCursor {
            index: page.index + 1,
            after: page.next_after,
        };
        true
    }
    pub fn previous_page(&mut self) -> bool {
        if !self.previous_enabled() {
            return false;
        }
        let target = self.page.as_ref().unwrap().index - 1;
        self.desired = Some(target);
        self.cursor = self
            .previous
            .filter(|p| p.index == target)
            .unwrap_or(CatalogCursor {
                index: 0,
                after: None,
            });
        self.previous = None;
        true
    }
    pub fn next(&mut self) -> Option<(u64, Request)> {
        if self.retained_hidden || self.pending.is_some() || self.error.is_some() {
            return None;
        }
        self.desired?;
        self.serial = self.serial.checked_add(1)?;
        self.pending = Some(CatalogPending {
            local: self.serial,
            epoch: self.epoch,
            cursor: self.cursor,
        });
        Some((
            self.serial,
            Request::Playlists {
                after: self.cursor.after,
            },
        ))
    }
    pub fn not_admitted(&mut self, local: u64) -> bool {
        if self.pending.is_some_and(|p| p.local == local) {
            self.pending = None;
            true
        } else {
            false
        }
    }
    fn take(&mut self, local: u64) -> Result<Option<CatalogPending>, &'static str> {
        let Some(p) = self.pending else {
            return Err("No catalog request is pending");
        };
        if p.local != local {
            return Err("Catalog response ticket does not match");
        };
        self.pending = None;
        Ok((p.epoch == self.epoch).then_some(p))
    }
    /// Current/obsolete is separate from a mismatched local reply identity.
    pub fn failed(&mut self, local: u64, message: &str) -> Result<bool, &'static str> {
        let current = self.take(local)?.is_some();
        if current {
            self.error = Some(message.chars().take(2048).collect::<String>().into());
            self.desired = None;
        }
        Ok(current)
    }
    pub fn accept(
        &mut self,
        local: u64,
        revision: u64,
        next_after: Option<PlaylistId>,
        rows: Vec<CollectionRow>,
        lease: Option<CollectionLease>,
    ) -> Result<(), &'static str> {
        let Some(pending) = self.take(local)? else {
            return Ok(());
        };
        if self.revision.is_some_and(|r| r != revision) {
            // A fresh read is a currency witness, not authority to reuse an old
            // keyset cursor. Retire that projection and refetch from the head.
            // Each step still yields through the original asynchronous lane.
            self.reset(Some(revision));
            return Ok(());
        }
        if rows.len() > MAX_PAGE_ROWS {
            return self.invalid();
        }
        let mut previous = pending.cursor.after;
        for row in &rows {
            let CollectionId::Playlist(id) = row.stamp.id else {
                return self.invalid();
            };
            if previous.is_some_and(|old| id <= old)
                || row.name.len() > 512
                || row.name.chars().count() > 128
                || row.name.trim().is_empty()
                || row.name.contains('\0')
            {
                return self.invalid();
            }
            previous = Some(id);
        }
        if rows.len() > MAX_PAGE_ROWS
            || next_after.is_some_and(|n| {
                previous.is_some_and(|p| n < p) || pending.cursor.after.is_some_and(|p| n <= p)
            })
        {
            return self.invalid();
        }
        self.revision = Some(revision);
        if Some(pending.cursor.index) == self.desired {
            self.page = Some(CatalogPage {
                revision,
                index: pending.cursor.index,
                after: pending.cursor.after,
                next_after,
                rows,
                lease,
            });
            self.desired = None;
            self.suspended = None;
            self.publication = self
                .publication
                .checked_add(1)
                .expect("catalog publication exhausted");
            Ok(())
        } else if let Some(after) = next_after {
            self.previous = Some(pending.cursor);
            self.cursor = CatalogCursor {
                index: pending.cursor.index + 1,
                after: Some(after),
            };
            Ok(())
        } else {
            self.invalid()
        }
    }
    /// A live count changes presentation, never catalog/action currency.
    pub fn publish_count(
        &mut self,
        stamp: kouphonic::collections::CollectionStamp,
        count: u64,
    ) -> bool {
        if self.retained_hidden {
            return false;
        }
        let Some(row) = self
            .page
            .as_mut()
            .and_then(|p| p.rows.iter_mut().find(|r| r.stamp == stamp))
        else {
            return false;
        };
        if row.count == Some(count) {
            return true;
        }
        row.count = Some(count);
        self.count_publication = self
            .count_publication
            .checked_add(1)
            .expect("catalog count publication exhausted");
        true
    }
    fn invalid(&mut self) -> Result<(), &'static str> {
        self.error = Some("Playlist catalog page is invalid or ended before its target.".into());
        self.desired = None;
        Err("Invalid catalog page")
    }
}

#[cfg(test)]
library_fixture_tests! {
    #[path = "../../dev/tests/collection_display.rs"]
    mod tests;
}
