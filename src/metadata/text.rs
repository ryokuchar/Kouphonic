//! Selected text metadata, independent of technical/playback admission.
//!
//! Callers retain the independent injected technical probe and apply their
//! source/job/membership fences before publishing. Only Complete supplies a
//! replacement snapshot (including explicitly empty fields). Failed/Partial
//! attempts MUST preserve the entire last-good snapshot. Nothing here writes
//! music, settings or a database, or schedules work.
//! The legacy `read_source` keeps its policy-3 carrier guard. `read_fields` uses
//! the accepted five-family native carrier policy and captured field registry.
mod contract;
mod fields;
pub(crate) mod framing;
mod parser;
mod resolver;
pub use contract::*;
pub use fields::{read_fields, read_fields_scoped};

use super::{MetadataError, check_cancel, reader::Reader};
use crate::import_source::IdentifiedSource;
use std::sync::atomic::AtomicBool;

/// Exact parser and application policy identity to persist with a successful read.
pub const ADAPTER_ID: &str = "kouphonic-text/3;lofty/0.25.4";
pub const MAX_SELECTED_BYTES: usize = 48 * 1024;
pub const MAX_VALUES: usize = 128;
pub const MAX_VALUES_PER_FIELD: usize = 32;

/// Synchronous, single-owner read of the exact selected identity/size/mtime.
/// Uses the existing verified read-only overlapped handle and completion owner.
/// Cancellation is cooperative between I/O/parser phases; synchronous parser CPU
/// work and a stalled driver have no forced interruption or completion deadline.
/// Lofty options are thread-local and are set on every call; use a dedicated
/// metadata worker (the adapter does not restore unknown caller Lofty options).
pub fn read_source(
    source: &IdentifiedSource,
    mapping: &Mapping,
    cancel: &AtomicBool,
) -> ReadOutcome {
    let mut stats = ReadStats::default();
    let result = (|| {
        check_cancel(cancel)?;
        let mut reader = Reader::open_source(source, cancel)?;
        let view = framing::view(&mut reader, cancel);
        stats.source_bytes_requested = reader.bytes_read;
        let view = view?;
        stats.view_bytes =
            view.bytes.len() + view.timestamps.iter().map(|t| t.bytes.len()).sum::<usize>();
        check_cancel(cancel)?;
        let native = parser::parse(view, cancel)?;
        stats.exposed_values = native.len();
        let snapshot = resolver::resolve(&native, mapping)?;
        check_cancel(cancel)?;
        Ok(snapshot)
    })();
    match result {
        Ok(snapshot) => ReadOutcome::Complete { snapshot, stats },
        Err(MetadataError::Unsupported(reason)) => ReadOutcome::Partial { reason, stats },
        Err(error) => ReadOutcome::Failed {
            failure: match error {
                MetadataError::Canceled => ReadFailure::Canceled,
                MetadataError::Io(_) => ReadFailure::IoOrSourceChanged,
                MetadataError::Limit(reason) => ReadFailure::Limit(reason),
                MetadataError::Invalid(reason) => ReadFailure::Malformed(reason),
                _ => ReadFailure::Parser,
            },
            stats,
        },
    }
}

#[cfg(test)]
#[path = "../../dev/tests/metadata_text.rs"]
mod tests;

pub(crate) use resolver::date as project_date;
