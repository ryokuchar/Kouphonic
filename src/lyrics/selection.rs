use super::parser::{Document, parse};
use crate::lyrics_contract::*;

/// Discriminant order is the fixed family/key tie-break, after sync and source kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum EmbeddedKind {
    VorbisLyrics,
    VorbisUnsyncedLyrics,
    Id3Uslt,
    ApeLyrics,
    ApeUnsyncedLyrics,
    Mp4Lyrics,
    Mp4FreeformLyrics,
    Mp4FreeformUnsyncedLyrics,
}
#[derive(Debug, PartialEq, Eq)]
pub enum Origin {
    Configured {
        field: crate::library_fields::FieldId,
    },
    Embedded {
        kind: EmbeddedKind,
        ordinal: u32,
        language: Option<[u8; 3]>,
        description: String,
    },
    Lrc,
    Txt,
}
impl Origin {
    fn rank(&self) -> (u8, u8, u32) {
        match self {
            Self::Configured { .. } => (0, 0, 0),
            Self::Embedded { kind, ordinal, .. } => (0, *kind as u8, *ordinal),
            Self::Lrc => (1, 0, 0),
            Self::Txt => (2, 0, 0),
        }
    }
    pub fn retained_capacity_bytes(&self) -> usize {
        match self {
            Self::Embedded { description, .. } => description.capacity(),
            _ => 0,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Issue {
    Io = 1,
    Malformed = 2,
    Unsupported = 4,
    Limit = 8,
    SourceChanged = 16,
    Cancelled = 32,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Diagnostics {
    pub issues: u8,
}
impl Diagnostics {
    pub fn complete(self) -> bool {
        self.issues == 0
    }
    pub fn contains(self, issue: Issue) -> bool {
        self.issues & issue as u8 != 0
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Work {
    pub embedded_candidates: usize,
    pub embedded_payload_bytes: usize,
    pub source_read_bytes: usize,
    pub decoded_bytes: usize,
}
#[derive(Debug)]
pub struct Selected {
    pub origin: Origin,
    pub document: Document,
}
#[derive(Debug)]
pub struct Selection {
    pub selected: Option<Selected>,
    pub diagnostics: Diagnostics,
    pub work: Work,
}
impl Selection {
    pub fn definitive_absence(&self) -> bool {
        self.selected.is_none() && self.diagnostics.complete()
    }
    pub fn qualified_fallback(&self) -> bool {
        self.selected.is_some() && !self.diagnostics.complete()
    }
    pub fn retained_capacity_bytes(&self) -> usize {
        self.selected.as_ref().map_or(0, |s| {
            s.origin.retained_capacity_bytes() + s.document.retained_capacity_bytes()
        })
    }
}
/// Sequential accumulator: at most the best document plus the current candidate.
#[derive(Default)]
pub struct Selector {
    best: Option<Selected>,
    pub diagnostics: Diagnostics,
    pub work: Work,
    sidecars: u8,
}
impl Selector {
    pub(crate) fn from_selection(selection: Selection) -> Self {
        Self {
            best: selection.selected,
            diagnostics: selection.diagnostics,
            work: selection.work,
            sidecars: 0,
        }
    }
    pub fn issue(&mut self, issue: Issue) {
        self.diagnostics.issues |= issue as u8;
    }
    pub fn charge_read(&mut self, bytes: usize) -> Result<(), Issue> {
        let n = self
            .work
            .source_read_bytes
            .checked_add(bytes)
            .filter(|n| *n <= MAX_SOURCE_READ_BYTES);
        if let Some(n) = n {
            self.work.source_read_bytes = n;
            Ok(())
        } else {
            self.issue(Issue::Limit);
            Err(Issue::Limit)
        }
    }
    /// Charge selected encoded payload before decoding it, including rejected occurrences.
    pub fn admit_candidate(&mut self, origin: &Origin, bytes: usize) -> Result<(), Issue> {
        let admitted = match origin {
            Origin::Configured { .. } => bytes <= crate::library_fields::MAX_VALUE_BYTES,
            Origin::Embedded { description, .. } => {
                if description.len() > MAX_LINE_BYTES
                    || self.work.embedded_candidates >= MAX_EMBEDDED_CANDIDATES
                {
                    false
                } else if let Some(n) = self
                    .work
                    .embedded_payload_bytes
                    .checked_add(bytes)
                    .filter(|n| *n <= MAX_EMBEDDED_PAYLOAD_BYTES)
                {
                    self.work.embedded_candidates += 1;
                    self.work.embedded_payload_bytes = n;
                    true
                } else {
                    false
                }
            }
            Origin::Lrc | Origin::Txt => {
                let bit = if matches!(origin, Origin::Lrc) { 1 } else { 2 };
                if self.sidecars & bit != 0 || bytes > MAX_SIDECAR_BYTES {
                    false
                } else {
                    self.sidecars |= bit;
                    true
                }
            }
        };
        if admitted {
            Ok(())
        } else {
            self.issue(Issue::Limit);
            Err(Issue::Limit)
        }
    }
    /// Call only once after admit_candidate and strict decoding. Returns true on replacement.
    pub fn consider_admitted(&mut self, origin: Origin, text: &str) -> Result<bool, Issue> {
        let description_bytes = match &origin {
            Origin::Embedded { description, .. } => description.len(),
            _ => 0,
        };
        let total = self
            .work
            .decoded_bytes
            .checked_add(text.len())
            .and_then(|n| n.checked_add(description_bytes))
            .filter(|n| *n <= MAX_DECODED_WORK_BYTES);
        let Some(total) = total else {
            self.issue(Issue::Limit);
            return Err(Issue::Limit);
        };
        self.work.decoded_bytes = total;
        let document = parse(text).map_err(|error| {
            let issue = match error {
                super::parser::ParseError::InvalidText => Issue::Malformed,
                _ => Issue::Limit,
            };
            self.issue(issue);
            issue
        })?;
        if !document.eligible {
            if !text.trim().is_empty() {
                self.issue(Issue::Malformed);
                return Err(Issue::Malformed);
            }
            return Ok(false);
        }
        // Tier precedes synchronization; external .lrc/.txt retain their
        // synchronization-first relative order inside the external tier.
        let tier = |o: &Origin| match o {
            Origin::Configured { .. } => 0,
            Origin::Embedded { .. } => 1,
            _ => 2,
        };
        let rank = (tier(&origin), !document.synchronized, origin.rank());
        if self
            .best
            .as_ref()
            .is_none_or(|b| rank < (tier(&b.origin), !b.document.synchronized, b.origin.rank()))
        {
            self.best = Some(Selected { origin, document });
            Ok(true)
        } else {
            Ok(false)
        }
    }
    pub fn consider(&mut self, origin: Origin, text: &str) -> Result<bool, Issue> {
        self.admit_candidate(&origin, text.len())?;
        self.consider_admitted(origin, text)
    }
    pub fn finish(self) -> Selection {
        Selection {
            selected: self.best,
            diagnostics: self.diagnostics,
            work: self.work,
        }
    }
}

/// Strict Unicode only for sidecars. No code-page inference or lossy replacement.
pub fn decode_sidecar(bytes: &[u8]) -> Result<String, Issue> {
    if bytes.len() > MAX_SIDECAR_BYTES {
        return Err(Issue::Limit);
    }
    if let Some(bytes) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        decode_utf16(bytes, true)
    } else if let Some(bytes) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        decode_utf16(bytes, false)
    } else {
        let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
        if bytes.len() > MAX_DOCUMENT_BYTES {
            return Err(Issue::Limit);
        }
        std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|_| Issue::Unsupported)
    }
}
pub(super) fn decode_utf16(bytes: &[u8], little: bool) -> Result<String, Issue> {
    if !bytes.len().is_multiple_of(2) {
        return Err(Issue::Malformed);
    }
    let units = bytes.as_chunks::<2>().0.iter().map(|b| {
        if little {
            u16::from_le_bytes([b[0], b[1]])
        } else {
            u16::from_be_bytes([b[0], b[1]])
        }
    });
    let mut text = String::new();
    for scalar in char::decode_utf16(units) {
        let scalar = scalar.map_err(|_| Issue::Malformed)?;
        if text.len() + scalar.len_utf8() > MAX_DOCUMENT_BYTES {
            return Err(Issue::Limit);
        }
        text.push(scalar);
    }
    Ok(text)
}
