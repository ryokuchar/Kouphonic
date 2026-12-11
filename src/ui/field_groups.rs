// GPL-3.0-only. One catalog batch and stamped group navigation; no SQL/worker.
use super::{GroupFieldRow, GroupValueRow};
#[path = "overview_projection.rs"]
pub(super) mod overview_projection;
use kouphonic::{
    library_fields::{FieldId, FieldRegistry, projection::RegistryStamp},
    page::{FieldUiBudget, FieldUiLease},
    query::{Direction, GroupId, Query},
};
use overview_projection::{OverviewModel, OverviewRow};
use slint::{Model, ModelNotify, ModelRc};
use std::sync::Arc;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CatalogStamp {
    pub registry: RegistryStamp,
    pub database_revision: u64,
    pub field: FieldId,
    pub request: u64,
    pub display_generation: u64,
}
impl CatalogStamp {
    pub fn scope_key(self) -> String {
        format!(
            "gf:{}:{}:{}:{}",
            self.registry.incarnation,
            self.database_revision,
            self.field.get(),
            self.request
        )
    }
    pub fn display_key(self) -> String {
        format!(
            "gv:{}:{}:{}:{}",
            self.registry.presentation_revision,
            self.registry.extraction_revision,
            self.display_generation,
            self.request
        )
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GroupHandle {
    pub stamp: CatalogStamp,
    pub id: GroupId,
}
pub struct CatalogItem<'a> {
    pub id: GroupId,
    pub missing: bool,
    pub label: &'a str,
    pub tracks: u64,
}
struct RailModel {
    rows: Vec<GroupFieldRow>,
    _lease: Arc<FieldUiLease>,
    notify: ModelNotify,
}
impl Model for RailModel {
    type Data = GroupFieldRow;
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
pub fn field_rail(
    registry: &FieldRegistry,
    selected: Option<FieldId>,
    budget: &FieldUiBudget,
) -> Result<ModelRc<GroupFieldRow>, String> {
    if registry.fields.len() > 33 {
        return Err("Field rail exceeds 33 entries".into());
    }
    let fields = registry.fields.iter().filter(|field| field.sidebar);
    let count = fields.clone().count();
    let bytes = fields
        .clone()
        // The current-label measurement string shares this rail publication's
        // lifetime and needs its own bounded Unicode text allowance.
        .map(|field| field.name.len() * 2 + 32 + std::mem::size_of::<GroupFieldRow>() + 128)
        .sum::<usize>()
        + 4096;
    let lease = budget.reserve(bytes).map_err(|e| e.to_string())?;
    let mut rows = Vec::new();
    rows.try_reserve_exact(count)
        .map_err(|_| "Field rail allocation failed")?;
    for field in fields {
        let icon_index = super::field_settings::effective_icon_index(field) as i32;
        rows.push(GroupFieldRow {
            token: field.id.get().to_string().into(),
            label: field.name.as_str().into(),
            icon_index,
            selected: selected == Some(field.id),
        });
    }
    Ok(ModelRc::new(RailModel {
        rows,
        _lease: lease,
        notify: ModelNotify::default(),
    }))
}
type ValueModel = OverviewModel<GroupValueRow, Arc<FieldUiLease>>;
impl OverviewRow for GroupValueRow {
    fn same_identity(&self, other: &Self) -> bool {
        self.token == other.token
            && self.missing == other.missing
            && self.label == other.label
            && self.count == other.count
    }
}
/// These objects belong to the original UI owner. Expected request admission
/// retires held handles before loading, even when old pixels remain visible.
#[derive(Default)]
pub struct GroupBrowser {
    expected: Option<CatalogStamp>,
    live: Option<CatalogStamp>,
    presented: Option<CatalogStamp>,
    ids: Vec<GroupId>,
    pub rows: ModelRc<GroupValueRow>,
    pub next_after: Option<GroupId>,
    pub loading: bool,
    pub error: String,
    last_request: u64,
    retired_rows: Option<ModelRc<GroupValueRow>>,
    model: Option<ModelRc<GroupValueRow>>,
}
impl GroupBrowser {
    /// A disposed catalog revokes browser demand, not the original pending SQL
    /// owner. Keep charged rows/delegates until normal projection retirement.
    pub fn revoke_demand(&mut self) {
        self.expected = None;
        self.live = None;
        self.loading = false;
        self.next_after = None;
    }
    pub fn expect(&mut self, stamp: CatalogStamp) -> Result<(), String> {
        if stamp.registry.incarnation == 0 || stamp.request == 0 {
            return Err("Invalid catalog publication".into());
        }
        if stamp.request <= self.last_request {
            return Err("Catalog request IDs must advance".into());
        }
        if self.presented.is_some_and(|old| {
            old.field != stamp.field
                || old.registry != stamp.registry
                || old.database_revision != stamp.database_revision
        }) {
            if self.retired_rows.is_some() {
                return Err("The original retiring group projection is still owned".into());
            }
            let old = std::mem::take(&mut self.rows);
            self.retired_rows = (old.row_count() > 0).then_some(old);
            self.model = None;
            self.ids = Vec::new();
            self.presented = None;
        }
        self.last_request = stamp.request;
        self.expected = Some(stamp);
        self.live = None;
        self.loading = true;
        self.next_after = None;
        self.error.clear();
        Ok(())
    }
    pub fn publish(
        &mut self,
        stamp: CatalogStamp,
        items: &[CatalogItem<'_>],
        selected: Option<GroupId>,
        next_after: Option<GroupId>,
        budget: &FieldUiBudget,
    ) -> Result<bool, String> {
        if self.expected != Some(stamp) {
            return Ok(false);
        }
        if self.live == Some(stamp) {
            return Ok(false);
        }
        if self.retired_rows.is_some() {
            return Err("The original retiring group projection is still owned".into());
        }
        if items.len() > 128
            || items.iter().enumerate().any(|(index, item)| {
                item.label.len() > 192
                    || item.label.contains('\0')
                    || items[..index].iter().any(|prior| prior.id == item.id)
            })
        {
            return Err("Invalid bounded group catalog".into());
        }
        // An empty physical catalog page can still carry a continuation cursor.
        // It has no rich rows or check sidecar to admit. Keep the replaced model
        // on the same retirement path so widget-held clones retain its charge.
        if items.is_empty() {
            let old = std::mem::take(&mut self.rows);
            self.retired_rows = (old.row_count() > 0).then_some(old);
            self.model = None;
            self.ids = Vec::new();
            self.live = Some(stamp);
            self.presented = Some(stamp);
            self.next_after = next_after;
            self.loading = false;
            self.error.clear();
            return Ok(true);
        }
        // Label record, displayed missing-value suffix and accessible label are
        // distinct text owners. Include formatting scratch/count/token framing.
        let lease = budget
            .reserve(128 * (3 * 192 + 4 * 32 + std::mem::size_of::<GroupValueRow>() + 256) + 8192)
            .map_err(|e| e.to_string())?;
        let mut rows = Vec::new();
        rows.try_reserve_exact(items.len())
            .map_err(|_| "Group row allocation failed")?;
        let mut ids = Vec::new();
        ids.try_reserve_exact(items.len())
            .map_err(|_| "Group handle allocation failed")?;
        for item in items {
            ids.push(item.id);
            rows.push(GroupValueRow {
                token: item.id.get().to_string().into(),
                label: if item.missing {
                    "Unknown".into()
                } else {
                    item.label.into()
                },
                missing: item.missing,
                count: item.tracks.to_string().into(),
                selected: selected == Some(item.id),
                checked: false,
                check_known: false,
                check_pending: false,
            });
        }
        let (model, retired) = ValueModel::publish(&self.rows, rows, lease);
        self.retired_rows = retired;
        self.rows = model.clone();
        self.ids = ids;
        self.model = Some(model);
        self.live = Some(stamp);
        self.presented = Some(stamp);
        self.next_after = next_after;
        self.loading = false;
        self.error.clear();
        Ok(true)
    }
    pub fn failed(&mut self, stamp: CatalogStamp, message: &str) -> bool {
        if self.expected != Some(stamp) {
            return false;
        }
        self.live = None;
        self.loading = false;
        self.error = kouphonic::library_fields::projection::cell_text(message, 1024);
        true
    }
    pub fn checks_for_page(
        &self,
        proof: kouphonic::worker::collections::groups::DisplayProof,
        checks: &[Option<kouphonic::worker::collections::groups::PageCheck>],
    ) -> Result<(), String> {
        // The selection owner can finish an old binding while navigating
        // away. Its reply can only paint the exact same live catalog page.
        if self.live.is_some_and(|stamp| {
            (stamp.request, stamp.display_generation) == (proof.page_request, proof.display_generation)
        }) {
            return self.checks(checks);
        }
        Ok(())
    }
    /// Bounded check sidecar updates retain the charged rich model, viewport and
    /// focused delegate identity. Validate the whole reply before changing bits.
    pub fn checks(
        &self,
        checks: &[Option<kouphonic::worker::collections::groups::PageCheck>],
    ) -> Result<(), String> {
        if checks.len() != self.ids.len()
            || checks
                .iter()
                .zip(&self.ids)
                .any(|(c, id)| c.is_none_or(|c| c.group != *id))
        {
            return Err("Group check page differs from the original catalog page".into());
        }
        if checks.is_empty() && self.presented.is_some() {
            return Ok(());
        }
        let Some(model) = &self.model else {
            return Err("Group catalog model is unavailable".into());
        };
        let model = model
            .as_any()
            .downcast_ref::<ValueModel>()
            .ok_or("Group projection owner differs")?;
        for (index, check) in checks.iter().enumerate() {
            model.update(index, |row| {
                row.checked = check.unwrap().checked;
                row.check_known = true;
                row.check_pending = false;
            });
        }
        Ok(())
    }
    pub fn intend_check(&self, group: Option<kouphonic::query::GroupId>, checked: bool) {
        let Some(model) = &self.model else {
            return;
        };
        let Some(model) = model.as_any().downcast_ref::<ValueModel>() else {
            return;
        };
        for (index, id) in self.ids.iter().enumerate() {
            if group.is_some_and(|group| group != *id) {
                continue;
            }
            model.update(index, |row| {
                row.checked = checked;
                row.check_known = true;
                row.check_pending = false;
            });
        }
    }
    pub fn invalidate_checks(&self, pending: bool) {
        let Some(model) = self
            .model
            .as_ref()
            .and_then(|m| m.as_any().downcast_ref::<ValueModel>())
        else {
            return;
        };
        for index in 0..self.ids.len() {
            model.update(index, |row| {
                row.check_known = false;
                row.check_pending = pending;
            });
        }
    }
    /// Transfer this owner to the root's bounded retiring set; release only
    /// after actual delegate retirement, never after an elapsed timer.
    pub fn take_retired_rows(&mut self) -> Option<ModelRc<GroupValueRow>> {
        self.retired_rows.take()
    }
    /// First detach the widget's models/actions, then retain returned owners
    /// through its real subtree/delegate disposal before dropping their leases.
    #[must_use]
    pub fn retire(&mut self) -> [Option<ModelRc<GroupValueRow>>; 2] {
        self.live = None;
        self.presented = None;
        self.expected = None;
        // Clear alone retains the previous page's handle allocation while the
        // browser is dormant (including after navigating away while hidden).
        self.ids = Vec::new();
        self.model = None;
        let rows = std::mem::take(&mut self.rows);
        self.next_after = None;
        self.loading = false;
        self.error.clear();
        [
            if rows.row_count() > 0 {
                Some(rows)
            } else {
                None
            },
            self.retired_rows.take(),
        ]
    }
    pub fn capture(&self, token: &str, scope: &str, display: &str) -> Result<GroupHandle, String> {
        let stamp = self.live.ok_or("Group catalog is unavailable")?;
        if self.loading
            || scope != stamp.scope_key()
            || display != stamp.display_key()
            || token.len() > 20
        {
            return Err("Stale group row".into());
        }
        let id = GroupId::new(token.parse().map_err(|_| "Invalid group token")?)
            .map_err(|e| e.to_string())?;
        if token != id.get().to_string() || !self.ids.contains(&id) {
            return Err("Unavailable group row".into());
        }
        Ok(GroupHandle { stamp, id })
    }
    pub fn accepts(&self, handle: GroupHandle) -> bool {
        self.live == Some(handle.stamp) && !self.loading && self.ids.contains(&handle.id)
    }
    pub fn tracks_query(&self, handle: GroupHandle) -> Result<Query, String> {
        if !self.accepts(handle) {
            return Err("Stale group navigation".into());
        }
        Query::for_field("", FieldId::TITLE, Direction::Ascending)
            .map(|query| query.in_group(handle.id))
            .map_err(|e| e.to_string())
    }
    #[cfg(test)]
    pub fn selected_field(
        &self,
        token: &str,
        scope: &str,
        display: &str,
        registry: &FieldRegistry,
    ) -> Result<FieldId, String> {
        let stamp = self.expected.ok_or("Field browser is unavailable")?;
        if self.loading
            || scope != stamp.scope_key()
            || display != stamp.display_key()
            || registry.presentation_revision != stamp.registry.presentation_revision
            || registry.extraction_revision != stamp.registry.extraction_revision
            || token.len() > 20
        {
            return Err("Stale field rail".into());
        }
        let id = FieldId::new(token.parse().map_err(|_| "Invalid field token")?)
            .map_err(|e| e.to_string())?;
        if token != id.get().to_string() || !registry.field(id).is_some_and(|field| field.sidebar) {
            return Err("Unavailable field rail entry".into());
        }
        Ok(id)
    }
}

#[cfg(test)]
#[path = "../../dev/tests/sidebar_model_lifetimes.rs"]
mod lifetime_tests;
