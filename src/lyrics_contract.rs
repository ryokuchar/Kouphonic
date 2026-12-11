//! Shared lyric identities and budgets. Parsing and presentation are separate owners.
use crate::query::TrackId;
pub const MAX_SIDECAR_BYTES: usize = 1024 * 1024;
pub const MAX_DOCUMENT_BYTES: usize = 128 * 1024;
pub const MAX_ROWS: usize = 2048;
pub const MAX_CUES: usize = 4096;
pub const MAX_LINE_BYTES: usize = 8192;
pub const MAX_EMBEDDED_CANDIDATES: usize = 128;
pub const MAX_EMBEDDED_PAYLOAD_BYTES: usize = 1024 * 1024;
pub const MAX_SOURCE_READ_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_DECODED_WORK_BYTES: usize = 1024 * 1024;
pub const MAX_RETAINED_BYTES: usize = 8 * 1024 * 1024;

/// Load lifetime: survives same-source Pause/Seek/Resume; never reuses incarnation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DocumentIdentity {
    pub track: TrackId,
    pub source_session: u64,
    pub incarnation: u64,
}
impl DocumentIdentity {
    pub fn valid(self) -> bool {
        self.source_session != 0 && self.incarnation != 0
    }
}
/// Fresh row publication renews transport generation; a held action never renews.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CueAction {
    pub document: DocumentIdentity,
    pub generation: u64,
    pub cue_id: u32,
    pub effective_ms: u64,
}
impl CueAction {
    pub fn current(self, document: DocumentIdentity, generation: u64) -> bool {
        self.document == document
            && self.document.valid()
            && generation != 0
            && self.generation == generation
    }
}
/// One positive-advance mapping for parser grouping, display and seek. The final
/// tracked seek boundary alone may clamp to a verified known media duration.
pub fn effective_time_ms(raw_ms: u64, offset_ms: i64) -> Option<u64> {
    if !(-600_000..=600_000).contains(&offset_ms) {
        return None;
    }
    let raw = i64::try_from(raw_ms).ok()?;
    raw.checked_sub(offset_ms).map(|n| n.max(0) as u64)
}
