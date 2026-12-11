//! Borrowed presenter input. The publication owner retains document/source and
//! resource leases; a UI adapter copies only its bounded visible row window.
use crate::{
    lyrics::{
        Document,
        state::{Clock, Mode, PositionAck, Transport},
    },
    lyrics_contract::DocumentIdentity,
    settings::{FontSettings, LyricPreferences, MotionSpeed},
};
#[derive(Clone, Copy)]
pub struct Frame<'a> {
    pub identity: Option<DocumentIdentity>,
    pub document: Option<&'a Document>,
    pub transport: Option<Transport>,
    pub mode: Mode,
    pub clock: Option<Clock>,
    pub position_ack: Option<PositionAck>,
    pub seek_available: bool,
    pub loading: bool,
    pub qualified_fallback: bool,
    pub message: &'a str,
    pub fonts: FontSettings,
    pub preferences: LyricPreferences,
    pub motion_speed: MotionSpeed,
    pub reduced_motion: bool,
}
