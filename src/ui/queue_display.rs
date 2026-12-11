//! GPL-3.0-only. Two admitted dense pages, bounded physical continuations and
//! consumed-current live ranks. This owner never polls a worker or opens a scope.
use super::{QueueTrackRow, queue_presentation};
use kouphonic::{
    application::CollectionPayload as Payload,
    collections::{CollectionMember, CollectionStamp},
    page::{MAX_PAGE_ROWS, Page, PageBudget, PageBuilder, PageStamp},
    worker::collections::{Request, ScanToken},
};
use slint::{Model, ModelNotify};
use std::{cell::RefCell, sync::Arc};

#[path = "queue_follow.rs"]
pub mod queue_follow;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FollowTarget {
    pub stamp: CollectionStamp,
    pub member: CollectionMember,
    pub rank: u64,
    /// Consumed-current/visibility identity, independent of row page tokens.
    pub epoch: u64,
}

#[derive(Clone, Copy)]
enum Phase {
    Count,
    BeginCount,
    CountScan(ScanToken),
    Rank,
    RankScan(ScanToken),
    Idle,
    Seek {
        target: u64,
        after: Option<u64>,
        rank: u64,
    },
    Load {
        target: u64,
        after: Option<u64>,
    },
}
struct Pending {
    local: u64,
    epoch: u64,
    phase: Phase,
}
struct PresentedPage {
    // Copies are made once after borrowed admission; row_data only shares text.
    rows: Vec<QueueTrackRow>,
    positions: Vec<u64>,
    stamp: CollectionStamp,
    // Drop text before its admission owner.
    page: Arc<Page>,
}
// A current-only projection changes at most the two retained pages. Keep the
// notification list on the stack and release the model borrow before callbacks.
struct CurrentChanges {
    rows: [usize; 2 * MAX_PAGE_ROWS],
    len: usize,
}
impl Default for CurrentChanges {
    fn default() -> Self {
        Self {
            rows: [0; 2 * MAX_PAGE_ROWS],
            len: 0,
        }
    }
}
struct State {
    window_active: bool,
    suspended: bool,
    number_labels_dirty: bool,
    stamp: Option<CollectionStamp>,
    current: Option<CollectionMember>,
    consumed: Option<CollectionMember>,
    count: Option<u64>,
    current_rank: Option<u64>,
    // Last proved display pair under stamp. A pending replacement rank does
    // not erase these pixels or grant this pair new follow/action authority.
    presentation: Option<(CollectionMember, u64)>,
    // The pair actually encoded in retained rows. Hidden observations may
    // advance presentation without allocating labels until the next exposure.
    row_presentation: Option<(CollectionMember, u64)>,
    targets: [u64; 2],
    viewport_targets: [u64; 2],
    follow_target: Option<FollowTarget>,
    current_epoch: u64,
    page_serial: u64,
    pages: Vec<PresentedPage>,
    // At most two scalar rank/physical anchors, never an all-ID index.
    anchors: Vec<(u64, Option<u64>)>,
    builder: Option<PageBuilder>,
    filled: usize,
    assembly_positions: [u64; MAX_PAGE_ROWS],
    phase: Phase,
    pending: Option<Pending>,
    epoch: u64,
    serial: u64,
    error: Option<String>,
}
pub struct QueueDisplay {
    state: RefCell<State>,
    budget: PageBudget,
    notify: ModelNotify,
    // Cold rows share this text through every delegate/paint, just like the
    // library models; row_data never allocates a fresh loading label.
    placeholder: QueueTrackRow,
}
impl QueueDisplay {
    pub fn new(budget: PageBudget) -> Self {
        Self {
            budget,
            notify: ModelNotify::default(),
            placeholder: QueueTrackRow {
                title: "Loading…".into(),
                ..Default::default()
            },
            state: RefCell::new(State {
                window_active: true,
                suspended: false,
                number_labels_dirty: true,
                stamp: None,
                current: None,
                consumed: None,
                count: None,
                current_rank: None,
                presentation: None,
                row_presentation: None,
                targets: [0, 128],
                viewport_targets: [0, 128],
                follow_target: None,
                current_epoch: 0,
                page_serial: 0,
                pages: Vec::with_capacity(2),
                anchors: Vec::with_capacity(2),
                builder: None,
                filled: 0,
                assembly_positions: [0; MAX_PAGE_ROWS],
                phase: Phase::Idle,
                pending: None,
                epoch: 0,
                serial: 0,
                error: None,
            }),
        }
    }
    pub fn bind(&self, stamp: Option<CollectionStamp>, current: Option<CollectionMember>) {
        self.bind_observation(stamp, current, current);
    }
    /// Display history never supplies acknowledged consumption to follow.
    pub fn bind_observation(
        &self,
        stamp: Option<CollectionStamp>,
        display: Option<CollectionMember>,
        consumed: Option<CollectionMember>,
    ) {
        let mut s = self.state.borrow_mut();
        let current = stamp.and(display);
        let consumed = stamp.and(consumed);
        if s.stamp == stamp && s.current == current && s.consumed == consumed {
            return;
        }
        s.current_epoch = s
            .current_epoch
            .checked_add(1)
            .expect("queue current identity exhausted");
        s.follow_target = None;
        s.consumed = consumed;
        // An actual-current edge must retire old follow tickets without
        // restarting an unchanged display/rank lookup or replacing its rows.
        if s.stamp == stamp && s.current == current {
            return;
        }
        s.number_labels_dirty = true;
        s.epoch = s
            .epoch
            .checked_add(1)
            .expect("queue display identity exhausted");
        let same_membership = s.stamp == stamp && stamp.is_some();
        if !same_membership || current.is_none() {
            s.presentation = None;
        }
        s.stamp = stamp;
        s.current = current;
        s.current_rank = None;
        s.builder = None;
        s.filled = 0;
        s.error = None;
        let changes = if same_membership && s.count.is_some() {
            // An admitted rich page proves exact TrackId liveness and its dense
            // rank under this complete collection/library stamp. Physical
            // ordinal differences never establish a dense rank across gaps.
            s.current_rank = current.and_then(|member| retained_rank(&s, member));
            s.phase = if current.is_some() && s.current_rank.is_none() {
                Phase::Rank
            } else {
                Phase::Idle
            };
            Some(project_current(&mut s))
        } else {
            s.count = None;
            s.pages.clear();
            // Equality with retired rows cannot suppress a successor's labels.
            s.row_presentation = None;
            s.anchors.clear();
            None
        };
        if changes.is_none() {
            s.phase = if stamp.is_some() {
                Phase::Count
            } else {
                Phase::Idle
            };
        }
        // Accepted old requests remain owned and are consumed without publication.
        drop(s);
        if let Some(changes) = changes {
            self.notify_current(changes);
        } else {
            self.notify.reset();
        }
    }
    /// Native visibility fences content-driven resume while the window is hidden.
    pub fn set_window_active(&self, active: bool) -> bool {
        if std::mem::replace(&mut self.state.borrow_mut().window_active, active) == active {
            return false;
        }
        if !active {
            self.suspend_projection();
        }
        // Activation alone cannot expose retained rows. The normal presentation
        // turn must first bind the current membership/display/consumed identities.
        true
    }
    pub fn projection_visible(&self) -> bool {
        !self.state.borrow().suspended
    }
    /// Retain one charged page and scalar proofs, but expose no row authority.
    /// Composition must evict this page before competing page admission.
    pub fn suspend_projection(&self) {
        let mut s = self.state.borrow_mut();
        if s.suspended {
            return;
        }
        s.suspended = true;
        s.current_epoch = s
            .current_epoch
            .checked_add(1)
            .expect("queue current identity exhausted");
        s.follow_target = None;
        s.number_labels_dirty = true;
        s.epoch = s.epoch.checked_add(1).expect("queue suspension exhausted");
        s.builder = None;
        s.filled = 0;
        s.pages.truncate(1);
        s.phase = if s.count.is_none() {
            Phase::Count
        } else if s.current.is_some() && s.current_rank.is_none() {
            Phase::Rank
        } else {
            Phase::Idle
        };
        drop(s);
        self.notify.reset();
    }
    /// Reclaim the hidden lease before Songs/detail/catalog need shared slots.
    pub fn evict_suspended_projection(&self) {
        let mut s = self.state.borrow_mut();
        if s.suspended && !s.pages.is_empty() {
            s.pages.clear();
            s.number_labels_dirty = true;
        }
    }
    /// The caller supplies the current authoritative identity before exposure.
    /// A different full stamp invalidates all retained data through bind().
    #[cfg(test)]
    pub fn resume_projection(
        &self,
        stamp: Option<CollectionStamp>,
        current: Option<CollectionMember>,
    ) {
        self.resume_observation(stamp, current, current);
    }
    pub fn resume_observation(
        &self,
        stamp: Option<CollectionStamp>,
        display: Option<CollectionMember>,
        consumed: Option<CollectionMember>,
    ) {
        self.bind_observation(stamp, display, consumed);
        let was_suspended = {
            let mut s = self.state.borrow_mut();
            if !s.window_active {
                return;
            }
            let was_suspended = std::mem::replace(&mut s.suspended, false);
            s.number_labels_dirty |= was_suspended;
            if was_suspended {
                s.current_epoch = s
                    .current_epoch
                    .checked_add(1)
                    .expect("queue current identity exhausted");
                // Hidden captures never regain authority when retained pages reshow.
                let mut serial = s.page_serial;
                for page in &mut s.pages {
                    serial = serial
                        .checked_add(1)
                        .expect("queue page identity exhausted");
                    for ((row, source), ordinal) in page
                        .rows
                        .iter_mut()
                        .zip(page.page.rows())
                        .zip(&page.positions)
                    {
                        row.token = row_token(serial, source.id().get(), *ordinal).into();
                    }
                }
                s.page_serial = serial;
                // Hidden current changes update scalar proofs only. Rebase the
                // retained rows once, before any row/action authority returns.
                project_current(&mut s);
            }
            was_suspended
        };
        if was_suspended {
            self.notify.reset();
        }
    }
    fn notify_current(&self, changes: CurrentChanges) {
        for &index in &changes.rows[..changes.len] {
            self.notify.row_changed(index);
        }
    }
    pub fn viewport(&self, offsets: [u64; 2]) -> bool {
        let mut s = self.state.borrow_mut();
        s.viewport_targets = offsets;
        let offsets = s
            .follow_target
            .map_or(offsets, |target| follow_offsets(target.rank));
        if !set_targets(&mut s, offsets) {
            return false;
        }
        drop(s);
        self.notify.reset();
        true
    }
    pub fn capture_member(&self, token: &str) -> Option<(CollectionStamp, CollectionMember)> {
        let s = self.state.borrow();
        if s.suspended || token.is_empty() {
            return None;
        }
        let stamp = s.stamp?;
        for page in &s.pages {
            if page.stamp != stamp {
                continue;
            }
            if let Some(index) = page.rows.iter().position(|row| row.token.as_str() == token) {
                return Some((
                    stamp,
                    CollectionMember {
                        track: page.page.rows().get(index)?.id(),
                        ordinal: *page.positions.get(index)?,
                    },
                ));
            }
        }
        None
    }
    pub fn current_target(&self) -> Option<FollowTarget> {
        current_target(&self.state.borrow())
    }
    pub fn demand_follow(&self, target: FollowTarget) -> bool {
        let mut s = self.state.borrow_mut();
        if current_target(&s) != Some(target) {
            return false;
        }
        s.follow_target = Some(target);
        let changed = set_targets(&mut s, follow_offsets(target.rank));
        drop(s);
        if changed {
            self.notify.reset();
        }
        true
    }
    pub fn follow_ready(&self, target: FollowTarget) -> bool {
        let s = self.state.borrow();
        current_target(&s) == Some(target)
            && s.follow_target == Some(target)
            && s.pages.iter().any(|page| {
                page.stamp == target.stamp
                    && target
                        .rank
                        .checked_sub(page.page.offset())
                        .and_then(|i| usize::try_from(i).ok())
                        .is_some_and(|i| {
                            page.page
                                .rows()
                                .get(i)
                                .is_some_and(|row| row.id() == target.member.track)
                                && page.positions.get(i) == Some(&target.member.ordinal)
                        })
            })
    }
    pub fn cancel_follow(&self) {
        let mut s = self.state.borrow_mut();
        s.follow_target = None;
        let offsets = s.viewport_targets;
        let changed = set_targets(&mut s, offsets);
        drop(s);
        if changed {
            self.notify.reset();
        }
    }
    /// Only completion of this exact consumed-current reveal may release its
    /// demand. A retiring animation never owns a successor's page request.
    pub fn finish_follow(&self, target: FollowTarget) -> bool {
        if self.state.borrow().follow_target != Some(target) {
            return false;
        }
        self.cancel_follow();
        true
    }
    pub fn has_current(&self) -> bool {
        let s = self.state.borrow();
        !s.suspended && s.presentation.is_some()
    }
    pub fn busy(&self) -> bool {
        let s = self.state.borrow();
        !s.suspended
            && s.stamp.is_some()
            && s.error.is_none()
            && (s.pending.is_some()
                || !matches!(s.phase, Phase::Idle)
                || s.count.is_none()
                || s.targets.iter().any(|n| {
                    s.count.is_some_and(|c| *n < c)
                        && !s.pages.iter().any(|p| p.page.offset() == *n)
                }))
    }
    pub fn error(&self) -> Option<String> {
        self.state.borrow().error.clone()
    }
}

fn set_targets(s: &mut State, offsets: [u64; 2]) -> bool {
    if s.targets == offsets {
        return false;
    }
    s.targets = offsets;
    let previous_pages = s.pages.len();
    s.pages.retain(|p| offsets.contains(&p.page.offset()));
    s.number_labels_dirty |= previous_pages != s.pages.len();
    if matches!(s.phase, Phase::Seek{target,..}|Phase::Load{target,..} if !offsets.contains(&target))
    {
        s.epoch = s
            .epoch
            .checked_add(1)
            .expect("queue viewport identity exhausted");
        s.builder = None;
        s.filled = 0;
        s.phase = Phase::Idle;
    }
    true
}
fn follow_offsets(rank: u64) -> [u64; 2] {
    let first = rank / MAX_PAGE_ROWS as u64 * MAX_PAGE_ROWS as u64;
    [first, first + MAX_PAGE_ROWS as u64]
}
fn current_target(s: &State) -> Option<FollowTarget> {
    if s.suspended || s.consumed.is_none() || s.consumed != s.current {
        return None;
    }
    Some(FollowTarget {
        stamp: s.stamp?,
        member: s.current?,
        rank: s.current_rank?,
        epoch: s.current_epoch,
    })
}

impl QueueDisplay {
    #[cfg(test)]
    pub fn number_sample(&self) -> String {
        let s = self.state.borrow();
        let largest = s.count.unwrap_or(1).saturating_sub(1);
        // The full live count bounds both signed extremes, independent of page.
        format!("-{}", "8".repeat(largest.to_string().len()))
    }
    /// Sole metric consumer: unchanged turns do not gather, clone or join labels.
    /// Font/scale changes still remeasure the existing Slint text property.
    pub fn take_number_labels(&self) -> Option<Vec<slint::SharedString>> {
        let dirty = std::mem::take(&mut self.state.borrow_mut().number_labels_dirty);
        if !dirty {
            return None;
        }
        let labels = self.number_labels();
        // Eviction/rank preparation is not an empty-display publication. Keep
        // the host's measured lane until an admitted page supplies its labels.
        let s = self.state.borrow();
        if labels.is_empty() && !s.suspended && s.current_rank.is_none() && s.presentation.is_some() {
            None
        } else {
            Some(labels)
        }
    }
    /// Exact currently retained labels for font measurement, without a scan.
    pub fn number_labels(&self) -> Vec<slint::SharedString> {
        let s = self.state.borrow();
        if s.suspended {
            return Vec::new();
        }
        let mut labels = Vec::new();
        for row in s.pages.iter().flat_map(|p| &p.rows) {
            if !row.relative_number.is_empty() && !labels.contains(&row.relative_number) {
                labels.push(row.relative_number.clone());
            }
        }
        labels
    }
    pub fn next(&self) -> Option<(u64, Request)> {
        let mut s = self.state.borrow_mut();
        if s.suspended || s.pending.is_some() || s.error.is_some() {
            return None;
        }
        let stamp = s.stamp?;
        if matches!(s.phase, Phase::Idle) {
            let target = s.targets.iter().copied().find(|n| {
                s.count.is_some_and(|c| *n < c) && !s.pages.iter().any(|p| p.page.offset() == *n)
            })?;
            let (rank, after) = s
                .anchors
                .iter()
                .copied()
                .filter(|a| a.0 <= target)
                .max_by_key(|a| a.0)
                .unwrap_or((0, None));
            s.phase = if rank == target {
                Phase::Load { target, after }
            } else {
                Phase::Seek {
                    target,
                    after,
                    rank,
                }
            };
        }
        let request = match s.phase {
            Phase::Count => Request::Count(stamp),
            Phase::BeginCount => Request::BeginCount(stamp),
            Phase::CountScan(token) | Phase::RankScan(token) => Request::Scan(token),
            Phase::Rank => Request::BeginRank {
                stamp,
                track: s.current?.track,
            },
            Phase::Seek { after, .. } => Request::Members { stamp, after },
            Phase::Load { after, .. } => {
                if s.builder.is_none() {
                    s.builder = self.budget.reserve().ok();
                }
                s.builder.as_ref()?;
                Request::RichMembers { stamp, after }
            }
            Phase::Idle => return None,
        };
        s.serial = s
            .serial
            .checked_add(1)
            .expect("queue request identity exhausted");
        let local = s.serial;
        s.pending = Some(Pending {
            local,
            epoch: s.epoch,
            phase: s.phase,
        });
        Some((local, request))
    }
    pub fn not_admitted(&self, local: u64) {
        let mut s = self.state.borrow_mut();
        if s.pending.as_ref().is_some_and(|p| p.local == local) {
            s.pending = None;
        }
    }
    /// Consume only the matching reply. The host may project a failure only
    /// when this original request still belongs to the current display epoch.
    pub fn failed(&self, local: u64, error: &str) -> bool {
        let mut s = self.state.borrow_mut();
        if !s.pending.as_ref().is_some_and(|p| p.local == local) {
            return false;
        }
        let pending = s.pending.take().unwrap();
        if pending.epoch != s.epoch {
            return false;
        }
        s.error = Some(error.chars().take(2048).collect());
        s.builder = None;
        s.phase = Phase::Idle;
        true
    }
    pub fn accept(&self, local: u64, payload: Payload) -> Result<(), &'static str> {
        let mut s = self.state.borrow_mut();
        if !s.pending.as_ref().is_some_and(|p| p.local == local) {
            return Err("Queue reply identity does not match");
        }
        let pending = s.pending.take().unwrap();
        if pending.epoch != s.epoch {
            return Ok(());
        }
        let rank_only =
            s.count.is_some() && matches!(pending.phase, Phase::Rank | Phase::RankScan(_));
        let previous_rank = s.current_rank;
        let previous_presentation = s.presentation;
        let result = Self::consume(&mut s, pending.phase, payload);
        if let Err(error) = result {
            s.error = Some(error.into());
            s.builder = None;
            s.phase = Phase::Idle;
        }
        let changes =
            (rank_only && (previous_rank != s.current_rank || previous_presentation != s.presentation))
                .then(|| project_current(&mut s));
        drop(s);
        if let Some(changes) = changes {
            self.notify_current(changes);
        } else if !rank_only {
            self.notify.reset();
        }
        result
    }
    fn consume(s: &mut State, phase: Phase, payload: Payload) -> Result<(), &'static str> {
        let stamp = s.stamp.ok_or("Queue display has no stamp")?;
        match (phase, payload) {
            (Phase::Count, Payload::OptionalNumber(count)) => {
                if let Some(count) = count {
                    if count > i32::MAX as u64 {
                        return Err("Queue exceeds model index limits");
                    }
                    s.count = Some(count);
                    s.phase = if s.current.is_some() {
                        Phase::Rank
                    } else {
                        Phase::Idle
                    };
                } else {
                    s.phase = Phase::BeginCount;
                }
            }
            (Phase::BeginCount | Phase::Rank, Payload::Scan(token)) => {
                if let Some(token) = token {
                    let rank = matches!(phase, Phase::Rank);
                    if token.stamp() != stamp
                        || token.rank_track()
                            != if rank {
                                s.current.map(|c| c.track)
                            } else {
                                None
                            }
                    {
                        return Err("Queue scan anchor changed");
                    }
                    s.phase = if rank {
                        Phase::RankScan(token)
                    } else {
                        Phase::CountScan(token)
                    };
                } else if matches!(phase, Phase::Rank) {
                    s.presentation = None;
                    s.phase = Phase::Idle;
                } else {
                    return Err("Queue count was unavailable");
                }
            }
            (
                Phase::CountScan(expected) | Phase::RankScan(expected),
                Payload::ScanProgress { token, progress },
            ) => {
                let rank = matches!(phase, Phase::RankScan(_));
                if token.stamp() != stamp
                    || token.rank_track() != expected.rank_track()
                    || token.rank_track()
                        != if rank {
                            s.current.map(|c| c.track)
                        } else {
                            None
                        }
                    || progress.inspected > MAX_PAGE_ROWS
                {
                    return Err("Queue scan identity changed");
                }
                if progress.complete {
                    if rank {
                        if s.count.is_none_or(|count| progress.count >= count)
                            || s.current.is_some_and(|member| {
                                retained_rank(s, member)
                                    .is_some_and(|known| known != progress.count)
                            })
                        {
                            return Err("Queue current identity and live rank disagree");
                        }
                        s.current_rank = Some(progress.count);
                        s.phase = Phase::Idle;
                    } else {
                        if progress.count > i32::MAX as u64 {
                            return Err("Queue exceeds model index limits");
                        }
                        s.count = Some(progress.count);
                        s.phase = if s.current.is_some() {
                            Phase::Rank
                        } else {
                            Phase::Idle
                        };
                    }
                } else {
                    s.phase = if rank {
                        Phase::RankScan(token)
                    } else {
                        Phase::CountScan(token)
                    };
                }
            }
            (
                Phase::Seek {
                    target,
                    after,
                    rank,
                },
                Payload::Members {
                    stamp: actual,
                    rows,
                    next_after,
                    inspected,
                },
            ) => {
                validate_chunk(
                    stamp,
                    actual,
                    after,
                    rows.iter().map(|r| r.ordinal),
                    rows.len(),
                    next_after,
                    inspected,
                )?;
                let mut previous = after;
                for (index, row) in rows.iter().enumerate() {
                    if rank + index as u64 == target {
                        s.phase = Phase::Load {
                            target,
                            after: previous,
                        };
                        remember(s, target, previous);
                        return Ok(());
                    }
                    previous = Some(row.ordinal);
                }
                if next_after.is_none() {
                    return Err("Queue seek ended before its live count");
                }
                s.phase = Phase::Seek {
                    target,
                    after: next_after,
                    rank: rank + rows.len() as u64,
                };
            }
            (
                Phase::Load { target, after },
                Payload::RichMembers {
                    stamp: actual,
                    page,
                    positions,
                    next_after,
                    inspected,
                },
            ) => {
                validate_chunk(
                    stamp,
                    actual,
                    after,
                    positions.iter().copied(),
                    page.rows().len(),
                    next_after,
                    inspected,
                )?;
                if positions.len() != page.rows().len() {
                    return Err("Queue position sidecar does not match");
                }
                let builder = s.builder.as_mut().ok_or("Queue page has no admission")?;
                let expected = (s.count.unwrap_or(0).saturating_sub(target))
                    .min(MAX_PAGE_ROWS as u64) as usize;
                // Assembly has bounded rows. PageBuilder exposes no owned row escape.
                let mut filled = s.filled;
                let take = page.rows().len().min(expected.saturating_sub(filled));
                for row in page.rows().iter().take(take) {
                    builder
                        .push_projection(row.id(), row.title(), "", "")
                        .map_err(|_| "Queue page exceeds admission")?;
                }
                s.assembly_positions[filled..filled + take].copy_from_slice(&positions[..take]);
                filled += take;
                if filled == expected {
                    charge_projection(s.builder.as_mut().unwrap(), filled)?;
                    let mut retained_positions = Vec::new();
                    retained_positions
                        .try_reserve_exact(MAX_PAGE_ROWS)
                        .map_err(|_| "Queue positions allocation failed")?;
                    if retained_positions.capacity() > MAX_PAGE_ROWS {
                        return Err("Queue positions exceed their charged capacity");
                    }
                    retained_positions.extend_from_slice(&s.assembly_positions[..filled]);
                    let output = s.builder.take().unwrap().finish_at(
                        PageStamp {
                            query_generation: s.epoch,
                            db_generation: stamp.library_revision,
                        },
                        target,
                    );
                    s.page_serial = s
                        .page_serial
                        .checked_add(1)
                        .expect("queue page identity exhausted");
                    let rows = project_rows(
                        &output,
                        &retained_positions,
                        s.presentation.map(|(member, _)| member),
                        s.presentation.map(|(_, rank)| rank),
                        s.page_serial,
                    )?;
                    s.filled = 0;
                    if let Some(last) = positions.get(take.wrapping_sub(1)) {
                        remember(s, target + filled as u64, Some(*last));
                    }
                    s.pages.retain(|p| p.page.offset() != target);
                    if s.pages.len() == 2 {
                        s.pages.remove(0);
                    }
                    s.pages.push(PresentedPage {
                        page: output,
                        rows,
                        positions: retained_positions,
                        stamp,
                    });
                    s.number_labels_dirty = true;
                    s.phase = Phase::Idle;
                } else {
                    if next_after.is_none() {
                        return Err("Queue metadata ended before its live count");
                    }
                    s.filled = filled;
                    s.phase = Phase::Load {
                        target,
                        after: next_after,
                    };
                }
            }
            _ => return Err("Unexpected queue display response"),
        }
        Ok(())
    }
}
fn retained_rank(s: &State, member: CollectionMember) -> Option<u64> {
    s.pages.iter().find_map(|page| {
        page.page
            .rows()
            .iter()
            .enumerate()
            .position(|(index, row)| {
                row.id() == member.track && page.positions.get(index) == Some(&member.ordinal)
            })
            .map(|local| page.page.offset() + local as u64)
    })
}
fn project_current(s: &mut State) -> CurrentChanges {
    if let Some(pair) = s.current.zip(s.current_rank) {
        s.presentation = Some(pair);
    }
    let mut changed = CurrentChanges::default();
    if s.suspended || s.row_presentation == s.presentation {
        return changed;
    }
    s.row_presentation = s.presentation;
    for page in &mut s.pages {
        for (local, (source, row)) in page.page.rows().iter().zip(&mut page.rows).enumerate() {
            let rank = page.page.offset() + local as u64;
            let relative = number(rank, s.presentation.map(|(_, rank)| rank));
            let current = s.presentation.is_some_and(|(member, current_rank)| {
                member.track == source.id()
                    && member.ordinal == page.positions[local]
                    && current_rank == rank
            });
            if row.relative_number.as_str() != relative || row.current != current {
                row.relative_number = relative.into();
                row.current = current;
                changed.rows[changed.len] = rank as usize;
                changed.len += 1;
            }
        }
    }
    s.number_labels_dirty |= changed.len != 0;
    changed
}
fn remember(s: &mut State, rank: u64, after: Option<u64>) {
    s.anchors.retain(|a| a.0 != rank);
    if s.anchors.len() == 2 {
        s.anchors.remove(0);
    }
    s.anchors.push((rank, after));
}
fn validate_chunk(
    stamp: CollectionStamp,
    actual: CollectionStamp,
    after: Option<u64>,
    ordinals: impl Iterator<Item = u64>,
    count: usize,
    next: Option<u64>,
    inspected: usize,
) -> Result<(), &'static str> {
    if actual != stamp || count > MAX_PAGE_ROWS || inspected > MAX_PAGE_ROWS || count > inspected {
        return Err("Queue page stamp or bound changed");
    }
    let mut previous = after;
    for ordinal in ordinals {
        if previous.is_some_and(|p| ordinal <= p) {
            return Err("Queue physical cursor did not advance");
        }
        previous = Some(ordinal);
    }
    if next.is_some_and(|n| after.is_some_and(|a| n <= a) || previous.is_some_and(|p| n < p)) {
        return Err("Queue continuation did not advance");
    }
    Ok(())
}
fn number(rank: u64, current: Option<u64>) -> String {
    current
        .map(|c| (i128::from(rank) - i128::from(c)).to_string())
        .unwrap_or_default()
}
fn project_rows(
    page: &Page,
    positions: &[u64],
    current: Option<CollectionMember>,
    current_rank: Option<u64>,
    page_serial: u64,
) -> Result<Vec<QueueTrackRow>, &'static str> {
    if positions.len() != page.rows().len() {
        return Err("Queue row positions changed");
    }
    let tokens: Vec<_> = page
        .rows()
        .iter()
        .zip(positions)
        .map(|(r, ordinal)| row_token(page_serial, r.id().get(), *ordinal))
        .collect();
    let numbers: Vec<_> = (0..page.rows().len())
        .map(|i| number(page.offset() + i as u64, current_rank))
        .collect();
    let rows: Vec<_> = page
        .rows()
        .iter()
        .zip(&tokens)
        .zip(&numbers)
        .map(|((r, token), relative_number)| queue_presentation::Track {
            token,
            title: r.title(),
            relative_number,
            current: current.is_some_and(|c| c.track == r.id()) && current_rank.is_some(),
        })
        .collect();
    queue_presentation::admit_page(&rows, current_rank.is_some())
        .map_err(|_| "Queue projection exceeds presentation limits")?;
    // Bound both the retained title page and its once-copied Slint rows under
    // the same reservation. Repeater/renderer retirement remains a separate
    // bounded UI owner, as with the existing song model.
    let bytes = page.string_bytes()
        + rows
            .iter()
            // Current-only changes retain titles/tokens but can widen numbers.
            // Reserve the admitted maximum before the first row publication.
            .map(|r| r.token.len() + r.title.len() + 32)
            .sum::<usize>()
        + MAX_PAGE_ROWS * std::mem::size_of::<kouphonic::page::DisplayRow>()
        + rows.len() * std::mem::size_of::<QueueTrackRow>();
    if bytes > kouphonic::page::PAGE_RESERVED_BYTES {
        return Err("Queue page and Slint copies exceed their reservation");
    }
    if rows
        .iter()
        .enumerate()
        .any(|(i, r)| r.current && current_rank != Some(page.offset() + i as u64))
    {
        return Err("Queue current identity and live rank disagree");
    }
    Ok(rows
        .iter()
        .map(|r| QueueTrackRow {
            token: r.token.into(),
            title: r.title.into(),
            relative_number: r.relative_number.into(),
            current: r.current,
        })
        .collect())
}
fn row_token(page_serial: u64, track: i64, ordinal: u64) -> String {
    format!("q:{page_serial}:{track}:{ordinal}")
}
/// Charge the retained positions and all simultaneous projection capacities
/// before allocating them. Assembly's title bytes already belong to this page.
fn charge_projection(builder: &mut PageBuilder, count: usize) -> Result<(), &'static str> {
    let strings = builder.string_bytes() + count * (128 * 2 + 32 * 2);
    let row_bytes = MAX_PAGE_ROWS
        * (std::mem::size_of::<QueueTrackRow>()
            + std::mem::size_of::<queue_presentation::Track<'_>>()
            + 2 * std::mem::size_of::<String>()
            + std::mem::size_of::<u64>());
    let base_rows = MAX_PAGE_ROWS * std::mem::size_of::<kouphonic::page::DisplayRow>();
    if builder.string_bytes() + strings + row_bytes + base_rows
        > kouphonic::page::PAGE_RESERVED_BYTES
    {
        return Err("Queue page and projections exceed their shared reservation");
    }
    builder
        .charge_external(strings, row_bytes)
        .map_err(|_| "Queue projection admission failed")
}
impl Model for QueueDisplay {
    type Data = QueueTrackRow;
    fn row_count(&self) -> usize {
        let s = self.state.borrow();
        if s.suspended {
            0
        } else {
            s.count.unwrap_or(0) as usize
        }
    }
    fn row_data(&self, index: usize) -> Option<Self::Data> {
        let s = self.state.borrow();
        if s.suspended || index >= s.count.unwrap_or(0) as usize {
            return None;
        }
        for page in &s.pages {
            if let Some(local) = index.checked_sub(page.page.offset() as usize)
                && let Some(row) = page.rows.get(local)
            {
                return Some(row.clone());
            }
        }
        Some(self.placeholder.clone())
    }
    fn model_tracker(&self) -> &dyn slint::ModelTracker {
        &self.notify
    }
}

#[cfg(test)]
library_fixture_tests! {
    #[path = "../../dev/tests/queue_display.rs"]
    mod tests;
}
