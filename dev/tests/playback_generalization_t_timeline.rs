//! Exact production timeline tests in a narrow diagnostic context. Only its
//! structural error adapter is supplied here; no source/DSP/native permit is
//! mocked and no native adapter or device is loaded.
extern crate kouphonic_pcm_core as pcm;
#[path = "../../src/playback/session/content_map.rs"]
pub mod content_map;

pub mod playback {
    pub mod session {
        pub use crate::content_map;
    }
    pub mod typed_transport {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Error {
            Pcm(crate::pcm::Error),
            LedgerFull,
            Clock,
            Invariant,
            Busy,
            Stale,
            Capacity,
            HandoffPhaseLimit,
        }
        impl From<crate::pcm::Error> for Error {
            fn from(error: crate::pcm::Error) -> Self {
                Self::Pcm(error)
            }
        }
        pub type Result<T> = std::result::Result<T, Error>;
        #[allow(dead_code, reason = "The isolated timeline controls run without the qualification clock consumer")]
        pub mod timeline {
            include!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/src/playback/typed_transport/timeline.rs"
            ));
        }
    }
}
