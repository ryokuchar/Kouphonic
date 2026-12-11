// GPL-3.0-only. Compile current field-contract sources for the isolated UI check.
// Metadata/TrackId type dependencies come from the exact cached foundation crate.
pub use foundation::{metadata, query};
#[path = "../../src/library_fields.rs"]
pub mod library_fields;
