//! Accepted headless playback and separately scoped real-device output.
#[cfg(windows)]
pub mod app_engine;
#[cfg(feature = "legacy-diagnostics")]
mod controller;
#[cfg(feature = "legacy-diagnostics")]
pub mod conversion;
#[cfg(not(feature = "legacy-diagnostics"))]
#[path = "wire_format.rs"]
pub mod conversion;
#[cfg(feature = "legacy-diagnostics")]
pub mod decoder;
#[cfg(not(feature = "legacy-diagnostics"))]
#[path = "decoder_description.rs"]
pub mod decoder;
#[cfg(windows)]
#[path = "active.rs"]
pub mod device;
pub mod device_transport;
#[cfg(all(windows, feature = "legacy-diagnostics"))]
#[path = "device.rs"]
pub mod legacy_device;
pub mod navigation;
pub mod output_policy;
pub mod pcm;
#[cfg(windows)]
pub mod runtime;
pub mod session;
pub mod typed_transport;
#[cfg(feature = "legacy-diagnostics")]
pub use controller::{
    Playback, PlaybackCreateError, PlaybackError, PlaybackFailure, PlaybackState, RenderPort,
    Snapshot,
};
#[cfg(not(feature = "legacy-diagnostics"))]
mod failure;
#[cfg(not(feature = "legacy-diagnostics"))]
pub use failure::PlaybackFailure;
#[cfg(test)]
mod test_hooks;
