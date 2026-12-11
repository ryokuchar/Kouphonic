// GPL-3.0-only. Bounded physical-to-dense field assembly on the original collection lane.
use kouphonic::{
    collections::selection::MemberOrder,
    library_fields::{
        FieldRegistry,
        projection::{ProjectionStamp, RegistryStamp},
    },
    page::{FieldColumns, FieldPage, FieldPageBuilder, FieldWindow, PageBudget},
    worker::collections::{
        Request,
        selection::{self as s, ScopeStamp},
    },
};
use std::sync::Arc;
struct Assembly {
    target: u64,
    cursor: u64,
    builder: Option<FieldPageBuilder>,
}
// One assembly belongs to this UI owner and already includes its charged
// builder. Keep the bounded inline payload; boxing would add a per-load allocation.
#[expect(
    clippy::large_enum_variant,
    reason = "One bounded assembly per UI owner; preserve inline reservation ownership"
)]
enum Phase {
    Idle,
    Prepare,
    Seek {
        target: u64,
        after: Option<u64>,
        rank: u64,
    },
    Load(Assembly),
}
#[derive(Clone, Copy)]
enum Kind {
    Prepare,
    Seek,
    Page,
}
#[derive(Clone, Copy)]
struct Pending {
    local: u64,
    stamp: ProjectionStamp,
    kind: Kind,
}
pub(super) struct FieldDisplay {
    projection_suspended: bool,
    budget: PageBudget,
    scope: Option<ScopeStamp>,
    projection: Option<ProjectionStamp>,
    columns: Option<FieldColumns>,
    order: MemberOrder,
    phase: Phase,
    pending: Option<Pending>,
    serial: u64,
    pub count: Option<u64>,
    targets: [u64; 2],
    ready: Vec<(u64, usize)>,
    // At most two dense-rank/inclusive-physical cursor proofs. These never
    // retain a page or substitute for current row/action authority.
    anchors: [Option<(u64, u64)>; 2],
    pub pages: Vec<Arc<FieldPage>>,
    pub error: Option<String>,
    pub revision: u64,
}
impl FieldDisplay {
    pub(super) fn reply_current(&self, local: u64) -> bool {
        self.pending
            .is_some_and(|p| p.local == local && self.projection == Some(p.stamp))
    }
    pub(super) fn width_quiescent(&self) -> bool {
        self.pending.is_none() && matches!(self.phase, Phase::Idle) && self.pages.is_empty()
    }
    pub(super) fn can_rebind_width(
        &self,
        proof: &super::collections_binding::WidthAdoption,
    ) -> Result<(), String> {
        if !self.width_quiescent()
            || self.scope != Some(proof.old_scope())
            || self.projection != Some(proof.old_projection())
            || self.count != Some(proof.count())
            || self.order != proof.old_basis().order()
        {
            return Err("Field display is not quiescent for this width request".into());
        }
        Ok(())
    }
    pub(super) fn rebind_width(
        &mut self,
        proof: &super::collections_binding::WidthAdoption,
    ) -> Result<(), String> {
        self.can_rebind_width(proof)?;
        let columns = FieldColumns::from_registry(proof.registry()).map_err(|e| e.to_string())?;
        self.scope = Some(proof.scope());
        self.projection = Some(proof.projection());
        self.columns = Some(columns);
        self.revision += 1;
        Ok(())
    }
    pub fn new(budget: PageBudget) -> Self {
        Self {
            projection_suspended: false,
            budget,
            scope: None,
            projection: None,
            columns: None,
            order: MemberOrder::Sorted,
            phase: Phase::Idle,
            pending: None,
            serial: 0,
            count: None,
            targets: [0, 128],
            ready: Vec::with_capacity(2),
            anchors: [None, None],
            pages: Vec::with_capacity(2),
            error: None,
            revision: 0,
        }
    }
    pub fn clear(&mut self) {
        self.projection_suspended = false;
        self.scope = None;
        self.projection = None;
        self.columns = None;
        self.phase = Phase::Idle;
        self.count = None;
        self.ready.clear();
        self.anchors = [None, None];
        self.pages.clear();
        self.error = None;
        self.revision += 1;
    }
    pub fn bind(
        &mut self,
        scope: ScopeStamp,
        registry: RegistryStamp,
        definition: &FieldRegistry,
        order: MemberOrder,
    ) -> Result<(), String> {
        self.clear();
        self.columns = Some(FieldColumns::from_registry(definition).map_err(|e| e.to_string())?);
        self.scope = Some(scope);
        self.order = order;
        self.projection = Some(ProjectionStamp {
            registry,
            database_revision: scope.library_revision,
            scope_revision: scope.library_revision,
            scope_id: scope.token.table_scope(),
            display_generation: scope.token.display_epoch(),
        });
        self.phase = Phase::Prepare;
        Ok(())
    }
    pub fn targets(&self) -> [u64; 2] {
        self.targets
    }
    /// Suspend only after the original request/partial assembly has retired.
    /// Scope, count and bounded physical cursor proofs survive; payload and
    /// ready marks do not. Resume must fetch rows under the same current scope.
    pub fn suspend_projection(&mut self) -> bool {
        if self.pending.is_some() || !matches!(self.phase, Phase::Idle) {
            return false;
        }
        if !self.projection_suspended {
            self.projection_suspended = true;
            self.pages.clear();
            self.ready.clear();
            self.revision += 1;
        }
        true
    }
    pub fn resume_projection(&mut self) {
        self.projection_suspended = false;
    }
    pub fn stamp(&self) -> Option<ProjectionStamp> {
        self.projection
    }
    pub fn viewport(&mut self, first: u64, visible: usize) -> Result<bool, String> {
        let resident = Some(FieldWindow {
            first: self.targets[0],
        });
        let w = FieldWindow::for_viewport(first, visible, resident).map_err(|e| e.to_string())?;
        let targets = [w.first, w.second().ok_or("Field window overflow")?];
        if targets == self.targets {
            return Ok(false);
        }
        self.targets = targets;
        self.ready.retain(|(start, _)| targets.contains(start));
        self.pages.retain(|p| targets.contains(&p.start()));
        if matches!(self.phase,Phase::Seek{target,..} if !targets.contains(&target))
            || matches!(&self.phase,Phase::Load(a) if !targets.contains(&a.target))
        {
            self.phase = Phase::Idle;
        }
        Ok(true)
    }
    pub fn next(&mut self) -> Option<(u64, Request)> {
        if self.projection_suspended || self.pending.is_some() || self.error.is_some() {
            return None;
        }
        let scope = self.scope?;
        let stamp = self.projection?;
        if matches!(self.phase, Phase::Idle) {
            let target = self.targets.iter().copied().find(|n| {
                self.count.is_some_and(|count| *n < count)
                    && !self.ready.iter().any(|(start, _)| *start == *n)
            })?;
            let (rank, cursor) = if self.order == MemberOrder::Sorted {
                (target, target)
            } else {
                self.anchors
                    .iter()
                    .flatten()
                    .copied()
                    .filter(|(rank, _)| *rank <= target)
                    .max_by_key(|(rank, _)| *rank)
                    .unwrap_or((0, 0))
            };
            self.phase = if rank == target {
                Phase::Load(Assembly {
                    target,
                    cursor,
                    builder: None,
                })
            } else {
                Phase::Seek {
                    target,
                    after: cursor.checked_sub(1),
                    rank,
                }
            };
        }
        let (kind, request) = match &mut self.phase {
            Phase::Prepare => (Kind::Prepare, s::Request::BuildScope(scope.token)),
            Phase::Seek { after, .. } => (
                Kind::Seek,
                s::Request::ScopePage {
                    token: scope.token,
                    after: *after,
                },
            ),
            Phase::Load(a) => {
                if a.builder.is_none() {
                    a.builder = self.budget.reserve_fields(self.columns.clone()?).ok();
                    a.builder.as_ref()?;
                }
                (
                    Kind::Page,
                    s::Request::FieldPage {
                        token: scope.token,
                        projection: stamp,
                        start: a.cursor,
                    },
                )
            }
            Phase::Idle => return None,
        };
        self.serial = self.serial.checked_add(1)?;
        self.pending = Some(Pending {
            local: self.serial,
            stamp,
            kind,
        });
        Some((self.serial, Request::Selection(request)))
    }
    fn take(&mut self, local: u64) -> Result<Option<Pending>, String> {
        let p = self.pending.ok_or("No field display request is pending")?;
        if p.local != local {
            return Err("Field display ticket differs".into());
        }
        self.pending = None;
        Ok((self.projection == Some(p.stamp)).then_some(p))
    }
    pub fn not_admitted(&mut self, local: u64) {
        if self.pending.is_some_and(|p| p.local == local) {
            self.pending = None;
        }
    }
    pub fn failed(&mut self, local: u64, message: &str) -> Result<bool, String> {
        let current = self.take(local)?.is_some();
        if current {
            self.phase = Phase::Idle;
            self.error = Some(message.chars().take(2048).collect());
        }
        Ok(current)
    }
    pub fn accept_selection(&mut self, local: u64, response: &s::Response) -> Result<(), String> {
        let Some(p) = self.take(local)? else {
            return Ok(());
        };
        let result = self.consume_selection(p.kind, response);
        self.finish_response(result)
    }
    // A current malformed response is terminal for this display attempt. Drop
    // partial assembly and retain the error until an explicit fresh bind/clear;
    // returning an error alone would automatically request the same page again.
    fn finish_response(&mut self, result: Result<(), String>) -> Result<(), String> {
        if let Err(message) = &result {
            self.phase = Phase::Idle;
            self.error = Some(message.clone());
        }
        result
    }
    fn remember(&mut self, rank: u64, cursor: u64) {
        // Refresh an existing proof without evicting the other nearby proof.
        if let Some(anchor) = self.anchors.iter_mut().flatten().find(|a| a.0 == rank) {
            *anchor = (rank, cursor);
        } else {
            self.anchors = [self.anchors[1], Some((rank, cursor))];
        }
    }
    fn consume_selection(&mut self, kind: Kind, response: &s::Response) -> Result<(), String> {
        match (kind, response) {
            (Kind::Prepare, s::Response::Progress(progress)) => {
                if progress.complete {
                    self.count = Some(progress.rows);
                    self.phase = Phase::Idle;
                    self.revision += 1;
                }
                Ok(())
            }
            (Kind::Seek, s::Response::Page(page)) => {
                let Phase::Seek {
                    target,
                    after,
                    rank,
                } = &mut self.phase
                else {
                    return Ok(());
                };
                let mut prior = *after;
                let mut found = None;
                for row in page.rows() {
                    if prior.is_some_and(|old| row.ordinal() <= old) {
                        return Err("Field physical cursor did not advance".into());
                    }
                    prior = Some(row.ordinal());
                    if *rank == *target {
                        found = Some((*target, row.ordinal()));
                        break;
                    }
                    *rank = rank.checked_add(1).ok_or("Field rank overflow")?;
                }
                if let Some((target, cursor)) = found {
                    self.remember(target, cursor);
                    self.phase = Phase::Load(Assembly {
                        target,
                        cursor,
                        builder: None,
                    });
                } else if let Some(next) = page.next_after() {
                    if after.is_some_and(|old| next <= old) {
                        return Err("Field continuation did not advance".into());
                    }
                    *after = Some(next);
                } else {
                    return Err("Field display ended before its admitted count".into());
                }
                Ok(())
            }
            _ => Err("Unexpected field display response".into()),
        }
    }
    #[cfg(test)]
    pub fn accept_page(&mut self, local: u64, page: &Arc<FieldPage>) -> Result<(), String> {
        self.accept_owned_page(local, page.clone())
    }
    pub fn accept_owned_page(&mut self, local: u64, page: Arc<FieldPage>) -> Result<(), String> {
        let Some(p) = self.take(local)? else {
            return Ok(());
        };
        let result = self.consume_page(p, page);
        self.finish_response(result)
    }
    fn consume_page(&mut self, p: Pending, mut page: Arc<FieldPage>) -> Result<(), String> {
        if !matches!(p.kind, Kind::Page)
            || page.stamp() != p.stamp
            || self.columns.as_ref() != Some(page.columns())
            || page.rows().len() > 128
            || page.inspected() > 128
            || page.rows().len() > page.inspected()
        {
            return Err("Field page authority or span differs".into());
        }
        let Phase::Load(a) = &mut self.phase else {
            return Ok(());
        };
        if page.start() != a.cursor
            || page.rows().windows(2).any(|w| w[0].rank() >= w[1].rank())
            || page.rows().first().is_some_and(|r| r.rank() < a.cursor)
            || page.next_start().is_some_and(|next| {
                next <= a.cursor || page.rows().last().is_some_and(|r| next <= r.rank())
            })
        {
            return Err("Field physical page did not advance".into());
        }
        let expected = self.count.unwrap_or(0).saturating_sub(a.target).min(128) as usize;
        let builder = a
            .builder
            .as_mut()
            .ok_or("Field assembly reservation missing")?;
        if builder.is_empty() && page.rows().len() == expected {
            // Preserve the physical continuation before reframing the unique
            // incoming owner. A retained alias uses the original copy path.
            let following = page.next_start();
            page = match page.try_into_dense(a.target) {
                Ok(output) => {
                    let target = a.target;
                    self.ready.retain(|(n, _)| *n != target);
                    self.ready.push((target, expected));
                    self.pages.push(output);
                    self.phase = Phase::Idle; // Retire the unused builder.
                    if let Some(cursor) = following {
                        self.remember(target + expected as u64, cursor);
                    }
                    self.revision += 1;
                    return Ok(());
                }
                Err(shared) => shared,
            };
        }
        let take = expected
            .saturating_sub(builder.len())
            .min(page.rows().len());
        for (index, row) in page.rows().iter().enumerate().take(take) {
            let mut values = [""; 33];
            let mut markers = [None; 33];
            for (column, value) in values.iter_mut().enumerate().take(page.columns().len()) {
                *value = page.cell(index, column).ok_or("Invalid field cell")?;
                markers[column] = page.cell_marker(index, column);
            }
            builder
                .push_display(
                    row.id(),
                    row.rank(),
                    row.checked(),
                    &values[..page.columns().len()],
                    &markers[..page.columns().len()],
                )
                .map_err(|e| e.to_string())?;
        }
        if builder.len() == expected {
            let target = a.target;
            // A dense page can finish part-way through this physical reply.
            // In that case the first unused row, rather than next_start, is
            // the exact following dense-rank witness. Empty physical chunks
            // may still follow when all returned rows were consumed.
            let following = page
                .rows()
                .get(take)
                .map(|row| row.rank())
                .or(page.next_start());
            let builder = a.builder.take().unwrap();
            let output = builder.finish(p.stamp, target, expected, None);
            self.ready.retain(|(n, _)| *n != target);
            self.ready.push((target, expected));
            self.pages.push(output);
            self.phase = Phase::Idle;
            if let Some(cursor) = following {
                self.remember(target + expected as u64, cursor);
            }
            self.revision += 1;
        } else if let Some(next) = page.next_start() {
            a.cursor = next;
        } else {
            return Err("Field page ended before its admitted dense count".into());
        }
        Ok(())
    }
}

#[cfg(test)]
library_fixture_tests! {
    #[path = "../../dev/tests/field_display.rs"]
    mod tests;
}
