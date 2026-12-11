//! Original-startup admission occurs before Slint, COM or application threads.
use crate::decoder_provider::OptionalRuntime;
use std::sync::{Arc, OnceLock};
static RUNTIME: OnceLock<Arc<OptionalRuntime>> = OnceLock::new();
/// # Safety
/// Call once on original main before any UI/COM/worker/runtime initialization.
pub unsafe fn initialize() {
    let runtime = unsafe { OptionalRuntime::initialize_startup() };
    let _ = RUNTIME.set(runtime);
}
/// # Safety
/// Qualification process only; call on original main before worker/UI startup.
#[cfg(feature = "application-integration-controls")]
pub unsafe fn initialize_opus_qualification() {
    let runtime = unsafe { OptionalRuntime::initialize_opus_qualification_startup() };
    assert!(RUNTIME.set(runtime).is_ok(), "Runtime already initialized");
}
pub fn get() -> Arc<OptionalRuntime> {
    RUNTIME.get().cloned().unwrap_or_else(|| {
        OptionalRuntime::unavailable("Original-startup admission was not attached")
    })
}
