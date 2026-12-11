//! Frozen projection envelope and scalar authority seams for query/UI workers.
use super::*;
use crate::query::TrackId;
pub const PAGE_ROWS: usize = 128;
pub const ROW_TEXT_BYTES: usize = 1536;
pub const TITLE_TEXT_BYTES: usize = 384;
pub const ROW_DESCRIPTOR_BYTES: usize = 384;
pub const PAGE_OVERHEAD_BYTES: usize = 8192;
pub const PAGE_RESERVED_BYTES: usize = 256 * 1024;
pub const MAX_VISIBLE_ROWS: usize = 240;
pub const OVERSCAN_ROWS: usize = 16;
const _: () = assert!(
    PAGE_ROWS * (ROW_TEXT_BYTES + ROW_DESCRIPTOR_BYTES) + PAGE_OVERHEAD_BYTES
        <= PAGE_RESERVED_BYTES
);

/// Incarnation is assigned by the application after exact document mirror ACK;
/// revision equality alone never authorizes a replacement document/query.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RegistryStamp {
    pub incarnation: u64,
    pub presentation_revision: u64,
    pub extraction_revision: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ProjectionStamp {
    pub registry: RegistryStamp,
    pub database_revision: u64,
    pub scope_id: u64,
    pub scope_revision: u64,
    pub display_generation: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FieldAnchor {
    pub stamp: ProjectionStamp,
    pub rank: u64,
    pub track: TrackId,
}
/// Bounded visible prefix only; full values/keys stay in SQLite and details.
pub fn cell_text(text: &str, budget: usize) -> String {
    if text.len() <= budget {
        return text.into();
    }
    if budget < 3 {
        return String::new();
    }
    let mut end = (budget - 3).min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let mut result = String::with_capacity(end + 3);
    result.push_str(&text[..end]);
    result.push('…');
    result
}
pub fn other_cell_budget(visible_fields: usize) -> io::Result<usize> {
    if !(1..=MAX_FIELDS).contains(&visible_fields) {
        return Err(invalid("Visible columns exceed the projection contract"));
    }
    Ok(if visible_fields == 1 {
        0
    } else {
        ((ROW_TEXT_BYTES - TITLE_TEXT_BYTES) / (visible_fields - 1)).min(192)
    })
}
