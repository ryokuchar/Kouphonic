//! Isolated component harness; production modules, minimal TrackId stand-in only.
pub mod query {
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub struct TrackId(i64);
    impl TrackId {
        pub fn new(n: i64) -> Result<Self, ()> {
            if n > 0 { Ok(Self(n)) } else { Err(()) }
        }
        pub fn get(self) -> i64 {
            self.0
        }
    }
}
#[path = "../../../src/lyrics_contract.rs"]
pub mod lyrics_contract;
#[path = "../../../src/lyrics/parser.rs"]
pub mod parser;
#[path = "../../../src/lyrics/presentation.rs"]
pub mod presentation;
#[path = "../../../src/lyrics/state.rs"]
pub mod state;
pub mod lyrics {
    pub use crate::{embedded, model, parser, presentation, selection, source, state};
}
#[path = "../../../src/lyrics/embedded.rs"]
pub mod embedded;
#[path = "../../../src/import_source.rs"]
pub mod import_source;
#[path = "../../../src/lyrics/model.rs"]
pub mod model;
#[path = "../../../src/platform/import_source.rs"]
pub mod platform_import_source;
#[path = "../../../src/lyrics/selection.rs"]
pub mod selection;
#[path = "../../../src/lyrics/source.rs"]
pub mod source;
mod platform {
    pub(crate) use crate::platform_import_source as import_source;
    pub fn is_redirected(metadata: &std::fs::Metadata) -> bool {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
}
pub mod metadata {
    pub const MAX_METADATA_BYTES: usize = 128 * 1024;
    #[derive(Debug)]
    pub enum MetadataError {
        Canceled,
        Io(std::io::Error),
        Unsupported(&'static str),
        Invalid(&'static str),
        Limit(&'static str),
    }
    impl From<std::io::Error> for MetadataError {
        fn from(e: std::io::Error) -> Self {
            Self::Io(e)
        }
    }
    pub fn check_cancel(cancel: &std::sync::atomic::AtomicBool) -> Result<(), MetadataError> {
        if cancel.load(std::sync::atomic::Ordering::Acquire) {
            Err(MetadataError::Canceled)
        } else {
            Ok(())
        }
    }
    pub(crate) use crate::reader_impl as reader;
}
pub use metadata::{MAX_METADATA_BYTES, MetadataError, check_cancel};
#[allow(dead_code)]
#[path = "../../../src/metadata/reader.rs"]
pub(crate) mod reader_impl;
