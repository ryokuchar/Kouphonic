//! Capability policy is selected from recognized content before any decoder is
//! constructed. No runtime flag, caller-supplied probe, or decode error promotes
//! the optional FFmpeg route. Its exact qualification/bridge is a later gate.
use crate::{Container, Error, Result};

pub const CAPABILITY_REVISION: u32 = 5;
pub const SYMPHONIA_VERSION: &str = "0.6.1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackendRoute {
    SymphoniaPcm,
    SymphoniaExpanded,
    /// Required route for native FLAC, unavailable until exact bridge/runtime
    /// qualification is independently accepted. This is not a loaded backend.
    QualifiedOptionalFfmpeg,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnavailableReason {
    /// Symphonia 0.6.1 has F1 frame-boundary, F2 side33 reconstruction and F3
    /// partial-tail EOF blockers. No qualified optional FFmpeg bridge exists in
    /// this foundation. Recognized native FLAC must therefore remain unavailable.
    NativeFlacUnqualifiedF1F2F3,
}
impl UnavailableReason {
    pub fn message(self) -> &'static str {
        match self {
            Self::NativeFlacUnqualifiedF1F2F3 => {
                "Native FLAC is unavailable: Symphonia 0.6.1 is unqualified for frame boundaries, 32-bit stereo and partial-tail EOF (F1/F2/F3). The required optional FFmpeg path is not yet qualified."
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeAvailability {
    Available,
    Unavailable(UnavailableReason),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CapabilityDecision {
    pub revision: u32,
    pub container: Container,
    pub route: BackendRoute,
    pub availability: DecodeAvailability,
    pub symphonia_version: &'static str,
}
impl CapabilityDecision {
    pub(crate) fn require_local_decoder(self) -> Result<()> {
        match (self.route, self.availability) {
            (
                BackendRoute::SymphoniaPcm | BackendRoute::SymphoniaExpanded,
                DecodeAvailability::Available,
            ) => Ok(()),
            _ => Err(Error::CapabilityUnavailable(self)),
        }
    }
}

/// Technical recognition is not decode admission. This policy has no boolean
/// "FFmpeg installed/qualified" bypass; future promotion needs an explicit
/// reviewed rule plus exact backend identity, not a caller assertion or retry.
pub fn decode_capability(container: Container) -> CapabilityDecision {
    let (route, availability) = match container {
        Container::Wave | Container::Rf64 => {
            (BackendRoute::SymphoniaPcm, DecodeAvailability::Available)
        }
        Container::Aiff | Container::Mp3 | Container::OggVorbis => (
            BackendRoute::SymphoniaExpanded,
            DecodeAvailability::Available,
        ),
        Container::Flac => (
            BackendRoute::QualifiedOptionalFfmpeg,
            DecodeAvailability::Unavailable(UnavailableReason::NativeFlacUnqualifiedF1F2F3),
        ),
    };
    CapabilityDecision {
        // Preserve the exact r3 FLAC quarantine rule identity.
        revision: if container == Container::Flac {
            3
        } else {
            CAPABILITY_REVISION
        },
        container,
        route,
        availability,
        symphonia_version: SYMPHONIA_VERSION,
    }
}
