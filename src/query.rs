//! Bounded, platform-independent library query values.

use crate::library_fields::{FieldId, SearchFields};
use std::{error::Error, fmt, sync::Arc};

pub const MAX_QUERY_BYTES: usize = 4 * 1024;
pub const MAX_ANCHOR_BYTES: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Ascending,
    Descending,
}

/// The four admitted Songs columns. SQL identifiers never come from UI text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortColumn {
    Title,
    Artist,
    Album,
    Date,
}

impl SortColumn {
    pub(crate) fn expression(self) -> &'static str {
        match self {
            Self::Title => "sort_key",
            Self::Artist => "kouphonic_order_key(artist)",
            Self::Album => "kouphonic_order_key(album)",
            Self::Date => "kouphonic_order_blob(date_sort_key)",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Navigation {
    Next,
    Previous,
}

/// Stable database identity, independent of sorting and row position.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TrackId(i64);

impl TrackId {
    pub fn new(value: i64) -> Result<Self, QueryError> {
        if value <= 0 {
            return Err(QueryError::InvalidTrackId);
        }
        Ok(Self(value))
    }

    pub fn get(self) -> i64 {
        self.0
    }
}

/// Frozen filter and order. Search is a literal Unicode substring, with ASCII
/// case folding only. Whitespace is significant; Unicode normalization and
/// non-ASCII case folding are deliberately absent in this foundation stage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    // Frozen snapshots, scopes and headers share the complete bounded text.
    // The common empty filter has no allocation or reference-count work.
    search: Option<Arc<str>>,
    search_fields: Option<Arc<SearchFields>>,
    direction: Direction,
    column: SortColumn,
    field: Option<FieldId>,
    group: Option<GroupId>,
}

impl Query {
    pub fn new(search: &str, direction: Direction) -> Result<Self, QueryError> {
        Self::ordered(search, SortColumn::Title, direction)
    }

    pub fn ordered(
        search: &str,
        column: SortColumn,
        direction: Direction,
    ) -> Result<Self, QueryError> {
        // Check before copying or folding an untrusted parameter.
        if search.len() > MAX_QUERY_BYTES {
            return Err(QueryError::SearchTooLong);
        }
        if search.contains('\0') {
            return Err(QueryError::EmbeddedNul);
        }
        let search = if search.is_empty() {
            None
        } else {
            let mut text: Arc<str> = Arc::from(search);
            Arc::get_mut(&mut text).unwrap().make_ascii_lowercase();
            Some(text)
        };
        Ok(Self {
            search,
            search_fields: None,
            direction,
            column,
            field: None,
            group: None,
        })
    }

    pub fn search(&self) -> &str {
        self.search.as_deref().unwrap_or("")
    }

    pub fn direction(&self) -> Direction {
        self.direction
    }

    pub fn column(&self) -> SortColumn {
        self.column
    }

    /// Replace only the filter. Equivalent ASCII spellings keep the frozen
    /// allocation; validation still precedes comparison and any copying.
    pub fn with_search(&self, search: &str) -> Result<Self, QueryError> {
        if search.len() > MAX_QUERY_BYTES {
            return Err(QueryError::SearchTooLong);
        }
        if search.contains('\0') {
            return Err(QueryError::EmbeddedNul);
        }
        if self.search().eq_ignore_ascii_case(search) {
            return Ok(self.clone());
        }
        let mut query = Self::ordered(search, self.column, self.direction)?;
        if !search.is_empty() {
            query.search_fields = self.search_fields.clone();
        }
        query.field = self.field;
        query.group = self.group;
        Ok(query)
    }

    pub fn with_search_fields(mut self, fields: SearchFields) -> Self {
        if self.search.is_some() && self.search_fields.as_deref() != Some(&fields) {
            self.search_fields = Some(Arc::new(fields));
        }
        self
    }

    /// Change field ordering without copying or refolding the frozen filter.
    pub fn with_field_order(&self, field: FieldId, direction: Direction) -> Self {
        Self {
            search: self.search.clone(),
            search_fields: self.search_fields.clone(),
            direction,
            column: SortColumn::Title,
            field: Some(field),
            group: self.group,
        }
    }

    /// Arbitrary active field order uses the complete SQL projection, never a
    /// display prefix or the legacy public string anchor. Use prepared scopes.
    pub fn for_field(
        search: &str,
        field: FieldId,
        direction: Direction,
    ) -> Result<Self, QueryError> {
        let mut query = Self::new(search, direction)?;
        query.field = Some(field);
        Ok(query)
    }
    pub fn field(&self) -> Option<FieldId> {
        self.field
    }
    pub fn in_group(mut self, group: GroupId) -> Self {
        self.group = Some(group);
        self
    }
    pub fn group(&self) -> Option<GroupId> {
        self.group
    }

    /// Identifiers and parameter spellings are supplied by SQL owners only.
    /// The settings mirror switches legacy text off, including retired canonical
    /// fields that may still be present in the old denormalized search string.
    pub(crate) fn predicate_sql(&self, track: &str, search: &str) -> String {
        let group = self.group.map_or_else(|| "1".into(), |id| format!(
            "EXISTS(SELECT 1 FROM field_group_members gm JOIN field_groups g ON g.id=gm.group_id JOIN field_definitions d ON d.field=g.field AND d.active=1 WHERE gm.track_id={track}.id AND g.id={})", id.get()));
        if let Some(fields) = &self.search_fields {
            let ids = fields.ids().map(|id| id.get().to_string()).collect::<Vec<_>>().join(",");
            return format!(
                "({search}='' OR EXISTS(SELECT 1 FROM selected_values v JOIN field_definitions d ON d.field=v.field AND d.active=1 WHERE v.track_id={track}.id AND d.stable_id IN ({ids}) AND instr(lower(v.text),{search})>0)) AND ({group})"
            );
        }
        format!(
            "({search}='' OR (NOT EXISTS(SELECT 1 FROM field_registry) AND instr({track}.search_key,{search})>0) OR EXISTS(SELECT 1 FROM selected_values v JOIN field_definitions d ON d.field=v.field AND d.active=1 WHERE v.track_id={track}.id AND instr(lower(v.text),{search})>0)) AND ({group})"
        )
    }
}

/// Persistent nonreused catalog identity. Missing values have their own SQL
/// discriminator, so the literal text `Unknown` remains an ordinary value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GroupId(i64);
impl GroupId {
    pub fn new(value: i64) -> Result<Self, QueryError> {
        if value <= 0 {
            return Err(QueryError::InvalidGroupId);
        }
        Ok(Self(value))
    }
    pub fn get(self) -> i64 {
        self.0
    }
}

/// Captured key and ID. Later database renames do not mutate this anchor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Anchor {
    sort_key: Box<str>,
    id: TrackId,
}

impl Anchor {
    pub fn new(sort_key: &str, id: TrackId) -> Result<Self, QueryError> {
        if sort_key.len() > MAX_ANCHOR_BYTES {
            return Err(QueryError::AnchorTooLong);
        }
        if sort_key.contains('\0') {
            return Err(QueryError::EmbeddedNul);
        }
        Ok(Self {
            sort_key: sort_key.into(),
            id,
        })
    }

    pub fn sort_key(&self) -> &str {
        &self.sort_key
    }

    pub fn id(&self) -> TrackId {
        self.id
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueryError {
    InvalidGroupId,
    InvalidTrackId,
    SearchTooLong,
    AnchorTooLong,
    EmbeddedNul,
}

impl fmt::Display for QueryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidGroupId => "Group IDs must be positive.",
            Self::InvalidTrackId => "Track IDs must be positive.",
            Self::SearchTooLong => "Search text exceeds the 4096-byte limit.",
            Self::AnchorTooLong => "The captured sort key exceeds the 1024-byte limit.",
            Self::EmbeddedNul => "Query values cannot contain a NUL character.",
        })
    }
}

impl Error for QueryError {}

#[cfg(test)]
#[path = "../dev/tests/query_models.rs"]
mod model_tests;
