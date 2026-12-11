//! Transient, bounded local lyric documents. No SQL, UI, or audio owner is created here.
pub mod embedded;
pub mod model;
pub mod parser;
pub mod presentation;
pub mod selection;
pub mod source;
pub mod state;

pub use parser::{Cue, Document, Group, ParseError, Row, parse};
pub use selection::{EmbeddedKind, Origin, Selection, Selector};
