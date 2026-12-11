//! Actual std-only owner wake module; no Application/native dependency shell.
#[allow(dead_code, reason = "This control isolates the owner-wake path from production callers")]
#[path = "../../src/application/owner_wake.rs"]
mod owner_wake;
