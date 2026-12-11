//! Kouphonic's headless data, import and native-format playback foundation.
// The bounded resource-report JSON object expands past the default macro depth.
#![recursion_limit = "512"]

// The private fixtures and the UI's library paths need a single crate identity.
#[cfg(all(test, windows))]
extern crate self as kouphonic;

include!("crate_modules.rs");
