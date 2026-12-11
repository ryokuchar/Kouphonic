//! Focused public-API harness; source crate unit fixtures remain independent.
pub use kouphonic::{import_source, library_fields, metadata};
use library_fields::{FieldReadOutcome, FieldRegistry, FieldValueKind, NativeFamily};
use metadata::text::{ReadFailure, read_fields, read_fields_scoped};
use metadata::{MAX_FIELD_BYTES, MAX_METADATA_BYTES};
use std::sync::atomic::AtomicBool;
#[path = "field_text_reader.rs"]
mod tests;
