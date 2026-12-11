//! Borrowed projection surfaces: no owned domain payload is exposed from Reply.
use crate::collections::{
    CollectionCatalogPage, CollectionMember, CollectionStamp, CollectionSummary, MembershipPage,
    PlaylistId,
};

#[derive(Debug)]
/// ```compile_fail
/// use kouphonic::worker::collections::views::Summary;
/// fn escape(row: &Summary) -> Summary { row.clone() }
/// ```
pub struct Summary(pub(super) CollectionSummary);
impl Summary {
    pub fn view(&self) -> SummaryView<'_> {
        SummaryView(&self.0)
    }
}
#[derive(Debug)]
pub struct SummaryView<'a>(&'a CollectionSummary);
impl SummaryView<'_> {
    pub fn stamp(&self) -> CollectionStamp {
        self.0.stamp
    }
    pub fn name(&self) -> &str {
        self.0.name.as_str()
    }
    pub fn temporary(&self) -> bool {
        self.0.temporary
    }
    pub fn count(&self) -> Option<u64> {
        self.0.count
    }
    pub fn last_play_sequence(&self) -> u64 {
        self.0.last_play_sequence
    }
    pub fn has_cursor(&self) -> bool {
        self.0.has_cursor
    }
}
/// Rows borrow their Reply's charged payload. A consumer projecting strings into
/// a UI model must reserve its own projection budget before making those copies.
/// There is deliberately no Clone, Deref or owned domain extraction.
///
/// ```compile_fail
/// use kouphonic::worker::collections::views::Summaries;
/// fn escape(rows: &Summaries) -> Summaries { rows.clone() }
/// ```
#[derive(Debug)]
pub struct Summaries(pub(super) Vec<CollectionSummary>);
impl Summaries {
    pub fn rows(&self) -> impl ExactSizeIterator<Item = SummaryView<'_>> {
        self.0.iter().map(SummaryView)
    }
}
#[derive(Debug)]
/// ```compile_fail
/// use kouphonic::worker::collections::views::Catalog;
/// fn escape(page: &Catalog) -> Catalog { page.clone() }
/// ```
pub struct Catalog(pub(super) CollectionCatalogPage);
impl Catalog {
    pub fn revision(&self) -> u64 {
        self.0.revision
    }
    pub fn next_after(&self) -> Option<PlaylistId> {
        self.0.next_after
    }
    pub fn rows(&self) -> impl ExactSizeIterator<Item = SummaryView<'_>> {
        self.0.rows.iter().map(SummaryView)
    }
}
#[derive(Debug)]
/// ```compile_fail
/// use kouphonic::worker::collections::views::Members;
/// fn escape(page: &Members) -> Members { page.clone() }
/// ```
pub struct Members(
    pub(super) MembershipPage,
    pub(super) Option<std::sync::Arc<crate::page::Page>>,
);
#[derive(Debug)]
pub struct MemberView<'a>(&'a CollectionMember);
impl MemberView<'_> {
    pub fn track(&self) -> crate::query::TrackId {
        self.0.track
    }
    pub fn ordinal(&self) -> u64 {
        self.0.ordinal
    }
}
impl Members {
    pub(crate) fn rich(page: MembershipPage, metadata: std::sync::Arc<crate::page::Page>) -> Self {
        Self(page, Some(metadata))
    }
    /// Some only for RichMembers. None means this is a primitive IDs-only page,
    /// not an empty rich result. Metadata cannot escape its unique Reply owner.
    pub fn rich_rows(&self) -> Option<impl ExactSizeIterator<Item = RichMemberRow<'_>>> {
        self.1.as_ref().map(|page| {
            page.rows()
                .iter()
                .zip(&self.0.rows)
                .map(|(row, member)| RichMemberRow { row, member })
        })
    }
    pub fn string_bytes(&self) -> usize {
        self.1.as_ref().map_or(0, |page| page.string_bytes())
    }
    pub fn stamp(&self) -> CollectionStamp {
        self.0.stamp
    }
    pub fn next_after(&self) -> Option<u64> {
        self.0.next_after
    }
    pub fn inspected(&self) -> usize {
        self.0.inspected
    }
    pub fn rows(&self) -> impl ExactSizeIterator<Item = MemberView<'_>> {
        self.0.rows.iter().map(MemberView)
    }
}

#[derive(Debug)]
pub struct RichMemberRow<'a> {
    row: &'a crate::page::DisplayRow,
    member: &'a CollectionMember,
}
impl RichMemberRow<'_> {
    pub fn track(&self) -> crate::query::TrackId {
        self.row.id()
    }
    pub fn ordinal(&self) -> u64 {
        self.member.ordinal
    }
    pub fn title(&self) -> &str {
        self.row.title()
    }
    pub fn artist(&self) -> &str {
        self.row.artist()
    }
    pub fn album(&self) -> &str {
        self.row.album()
    }
    pub fn date(&self) -> &str {
        self.row.date()
    }
}

/// Owns the one admitted Page. Strings and row views cannot escape Reply;
/// frontend copies require their own byte reservation before projection.
/// ```compile_fail
/// use kouphonic::worker::collections::views::RichPage;
/// fn escape(page: &RichPage) -> RichPage { page.clone() }
/// ```
#[derive(Debug)]
pub struct RichPage {
    page: std::sync::Arc<crate::page::Page>,
    stamp: super::selection::ScopeStamp,
    positions: Vec<(u64, bool)>,
    next_start: Option<u64>,
    inspected: usize,
}
impl RichPage {
    pub(crate) fn new(
        page: std::sync::Arc<crate::page::Page>,
        stamp: super::selection::ScopeStamp,
        positions: Vec<(u64, bool)>,
        next_start: Option<u64>,
        inspected: usize,
    ) -> Self {
        Self {
            page,
            stamp,
            positions,
            next_start,
            inspected,
        }
    }
    pub fn stamp(&self) -> super::selection::ScopeStamp {
        self.stamp
    }
    /// None alone means EOF. Some may accompany zero projected rows.
    pub fn next_start(&self) -> Option<u64> {
        self.next_start
    }
    pub fn inspected(&self) -> usize {
        self.inspected
    }
    pub fn string_bytes(&self) -> usize {
        self.page.string_bytes()
    }
    pub fn rows(&self) -> impl ExactSizeIterator<Item = RichRow<'_>> {
        self.page
            .rows()
            .iter()
            .zip(&self.positions)
            .map(|(row, state)| RichRow { row, state })
    }
}
#[derive(Debug)]
pub struct RichRow<'a> {
    row: &'a crate::page::DisplayRow,
    state: &'a (u64, bool),
}
impl RichRow<'_> {
    pub fn track(&self) -> crate::query::TrackId {
        self.row.id()
    }
    pub fn ordinal(&self) -> u64 {
        self.state.0
    }
    pub fn checked(&self) -> bool {
        self.state.1
    }
    pub fn title(&self) -> &str {
        self.row.title()
    }
    pub fn artist(&self) -> &str {
        self.row.artist()
    }
    pub fn album(&self) -> &str {
        self.row.album()
    }
    pub fn date(&self) -> &str {
        self.row.date()
    }
}

/// Payload remains borrowed from the existing unique collection Reply owner.
#[derive(Debug)]
pub struct Fields(pub(super) std::sync::Arc<crate::page::FieldPage>);
impl Fields {
    pub fn view(&self) -> &crate::page::FieldPage {
        &self.0
    }
}
#[derive(Debug)]
pub struct Groups(
    pub(super) crate::database::field_groups::GroupPage,
    pub(super) super::groups::CatalogPageReceipt,
);
impl Groups {
    pub fn receipt(&self) -> super::groups::CatalogPageReceipt {
        self.1
    }
    pub fn view(&self) -> &crate::database::field_groups::GroupPage {
        &self.0
    }
}
