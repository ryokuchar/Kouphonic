//! Selected text and bounded technical-probe contracts. Import/refresh use the
//! injected technical service; legacy FLAC/WAV header inspection below is not
//! decoder capability admission and must not select a playback backend.
pub(crate) mod admission;
pub mod artwork;
pub mod loudness;
pub(crate) mod reader;
pub mod technical;
pub mod text;

use std::{
    fmt, io,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

pub const MAX_FIELD_BYTES: usize = 4096;
pub const MAX_METADATA_BYTES: usize = 128 * 1024;
pub const MAX_HEADER_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_CHUNKS: usize = 128;
pub const MAX_TAGS: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Metadata {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub date: String,
    /// Zero includes FLAC's unknown total marker; no payload scan is performed.
    pub duration_ms: u64,
    /// Zero includes unknown FLAC totals and genuinely empty PCM WAV sources.
    pub duration_frames: u64,
    pub sample_rate: u32,
    pub channels: u16,
    pub bits_per_sample: u16,
}

#[derive(Debug)]
pub enum MetadataError {
    Canceled,
    Io(io::Error),
    Unsupported(&'static str),
    Invalid(&'static str),
    Limit(&'static str),
    Native(i32),
    NativeVersion,
    Number(Box<crate::library_fields::snapshot::NumberDiagnostic>),
}
impl fmt::Display for MetadataError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Canceled => f.write_str("Metadata import canceled"),
            Self::Io(e) => write!(f, "Metadata file I/O failed: {e}"),
            Self::Unsupported(s) => write!(f, "Unsupported metadata input: {s}"),
            Self::Invalid(s) => write!(f, "Invalid metadata input: {s}"),
            Self::Limit(s) => write!(f, "Metadata input exceeds limit: {s}"),
            Self::Native(n) => write!(f, "Native metadata parser failed ({n})"),
            Self::Number(diagnostic) => write!(f, "{diagnostic}"),
            Self::NativeVersion => {
                f.write_str("FFmpeg runtime does not match the adopted 8.0.3 SDK")
            }
        }
    }
}
impl std::error::Error for MetadataError {}
impl From<io::Error> for MetadataError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}
pub(super) fn check_cancel(cancel: &AtomicBool) -> Result<(), MetadataError> {
    if cancel.load(Ordering::Acquire) {
        Err(MetadataError::Canceled)
    } else {
        Ok(())
    }
}

/// Legacy diagnostic header/text inspection, not decoder capability admission.
/// Reads only bounded headers and tags. The caller owns this operation until
/// return; cancellation requests do not authorize concurrent destruction.
pub fn probe(path: &Path, cancel: &AtomicBool) -> Result<Metadata, MetadataError> {
    check_cancel(cancel)?;
    let source = crate::import_source::identify(path)?;
    probe_source(&source, cancel)
}

/// Legacy diagnostic inspection, not the import/playback technical service.
/// Probes the exact scanner-selected identity/size/mtime, rejecting replacement
/// between enumeration and opening. The verified read handle denies writes and
/// deletion until this operation returns.
pub fn probe_source(
    source: &crate::import_source::IdentifiedSource,
    cancel: &AtomicBool,
) -> Result<Metadata, MetadataError> {
    check_cancel(cancel)?;
    let mut reader = reader::Reader::open_source(source, cancel)?;
    let projection = admission::admit(&mut reader, cancel)?;
    check_cancel(cancel)?;
    let mut result = Metadata {
        title: String::new(),
        artist: String::new(),
        album: String::new(),
        date: String::new(),
        duration_ms: projection.duration_ms,
        duration_frames: projection.duration_frames,
        sample_rate: projection.rate,
        channels: projection.channels,
        bits_per_sample: projection.bits,
    };
    // Compatibility inspection for old diagnostics only. A failed text read is
    // never synthesized into a Complete snapshot or a decoder capability.
    if let text::ReadOutcome::Complete { snapshot, .. } = text::read_source(
        source,
        &text::Mapping::defaults(1).expect("constant mapping"),
        cancel,
    ) {
        let scalar = |id| {
            snapshot
                .field(id)
                .values
                .first()
                .map_or_else(String::new, |v| v.text.clone())
        };
        result.title = scalar(text::FieldId::Title);
        result.artist = scalar(text::FieldId::Artist);
        result.album = scalar(text::FieldId::Album);
        result.date = normalize_date(scalar(text::FieldId::Date));
    }
    check_cancel(cancel)?;
    Ok(result)
}

#[cfg(test)]
mod tests;

/// Old MetadataProcessor.NormalizeDate collapses FFmpeg's same-year pair only.
fn normalize_date(value: String) -> String {
    // Old Collect selects the first nonblank, trimmed scalar tag value.
    let value = value.trim().to_owned();
    if let Some((year, date)) = value.split_once(';') {
        let year = year.trim();
        let date = date.trim();
        let b = date.as_bytes();
        if year.len() == 4
            && year.bytes().all(|c| c.is_ascii_digit())
            && b.len() == 10
            && b[..4] == *year.as_bytes()
            && b[4] == b'-'
            && b[7] == b'-'
            && b.iter()
                .enumerate()
                .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
        {
            let y = year.parse::<u32>().unwrap();
            let m = date[5..7].parse::<u32>().unwrap();
            let d = date[8..].parse::<u32>().unwrap();
            let leap = y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400));
            let days = match m {
                2 => {
                    if leap {
                        29
                    } else {
                        28
                    }
                }
                4 | 6 | 9 | 11 => 30,
                1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
                _ => 0,
            };
            if y > 0 && d > 0 && d <= days {
                return date.to_owned();
            }
        }
    }
    value
}
