#[cfg(all(feature="native-final-verification",feature="external-lifecycle-verification"))]
compile_error!("Select one native lifecycle diagnostic transport");
#[cfg(feature="external-lifecycle-verification")]
extern crate kouphonic_ffmpeg_external as kouphonic_ffmpeg_adapter;
// Private Application/DB fixture tests belong to this crate identity. The
// binary's shared UI source invokes the same registration without duplicating it.
#[cfg(all(test, windows, not(feature = "application-queue-tests")))]
macro_rules! library_fixture_tests {
    ($($item:item)*) => { $($item)* };
}
#[cfg(windows)]
pub mod application;
pub mod collections;
mod database;
pub mod decoder_provider;
#[cfg(feature="native-owner-hooks")]
pub use decoder_provider::{native_final_diagnostic,native_entry_retirement_diagnostic, native_preactivation_diagnostic, native_task_retirement_diagnostic, native_init_attachments_diagnostic};
pub mod eq_contract;
mod fallible_storage;
#[cfg(all(test, windows, not(feature = "application-queue-tests")))]
#[path = "ui.rs"]
mod ui;
pub use kouphonic_decoder_core as decoder_core;
pub mod import;
pub mod import_source;
pub mod library_fields;
pub mod lyrics;
pub mod lyrics_contract;
pub mod lyrics_ui_contract;
pub mod metadata;
#[cfg(feature = "legacy-diagnostics")]
mod native_identity;
pub mod ownership;
pub mod page;
mod platform;
#[cfg(all(windows, feature = "portable"))]
pub use platform::portable;
#[cfg(windows)]
pub use platform::{activation, file_picker, media_controls, session_end, tray, window};
#[cfg(all(test, windows))]
#[path = "../dev/tests/support/performance_round3.rs"]
mod performance_support;
#[cfg(all(windows, any(test, feature="ordinary-owner-verification")))]
#[path = "../dev/tests/support/owner_oom.rs"]
pub(crate) mod owner_oom_support;
#[cfg(all(windows, feature="ordinary-owner-verification"))]
#[path="playback/ordinary_owner_verification.rs"]
pub mod ordinary_owner_verification;
pub mod playback;
pub use kouphonic_pcm_core as pcm;
pub use kouphonic_processing as processing;
pub mod query;
pub mod settings;
#[path = "ui/source_viewport.rs"]
pub mod source_viewport;
mod sqlite_vfs;
pub mod storage;
#[cfg(test)]
mod test_support;

#[cfg(windows)]
pub mod ui_lifetime;
pub mod worker;

#[cfg(feature="native-owner-hooks")]
pub use decoder_provider::native_continuation_diagnostic;

#[cfg(feature="native-owner-hooks")]
#[path="../dev/diagnostics/support/native_owner_allocation.rs"]
pub mod native_owner_allocation;

#[cfg(feature="application-integration-controls")]
#[path="../dev/diagnostics/support/application_processing_controls.rs"]
pub mod application_processing_controls;
