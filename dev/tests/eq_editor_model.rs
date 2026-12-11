// GPL-3.0-only. Focused isolation harness while the current app graph is in flight.
// Canonical contracts and editor are compiled from CURRENT source, without any
// duplicate/stub profile wrappers. Existing baseline supplies unrelated source
// and PCM identities only. This does not establish current-root integration.
extern crate kouphonic_baseline;
extern crate self as kouphonic;
pub use kouphonic_baseline::{import_source, metadata, pcm, query};
#[path = "../../src/eq_contract.rs"]
pub mod eq_contract;
#[path = "../../src/ui/eq_editor.rs"]
pub mod eq_editor;
