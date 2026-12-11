//! Exact production transport-plan constructor with actual PCM layout/pools.
//! Also executable directly with rustc against the current PCM source rlib;
//! this avoids a competing whole-Application build while other lanes edit it.
extern crate kouphonic_pcm_core as pcm;

#[path = "../../src/playback/session/transport_plan.rs"]
pub mod transport_plan;
