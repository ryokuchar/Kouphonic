//! Bounded technical observations. The injected probe owns backend scheduling;
//! this module never loads a runtime, creates a codec, or reads selected tags.
use crate::import_source::IdentifiedSource;
use serde::{Deserialize, Serialize};
use std::{fmt, sync::atomic::AtomicBool, time::Duration};

pub const FORMAT_REVISION: u32 = 1;
pub const MAX_FACT_BYTES: usize = 4096;
pub const MAX_FINGERPRINT_BYTES: usize = 2048;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Backend {
    Symphonia,
    OptionalFfmpeg,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Container {
    Flac,
    Wave,
    Rf64,
    Aiff,
    Mp3,
    Vorbis,
    Adts,
    Mp4,
    Opus,
    WavPack,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Codec {
    Flac,
    Pcm,
    Mp3,
    Vorbis,
    AacLc,
    Alac,
    Opus,
    WavPack,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Native {
    Integer {
        signed: bool,
        container_bits: u8,
        valid_bits: u8,
    },
    F32,
    F64,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TotalKind {
    Unknown,
    Declared,
    Exact,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Trim {
    Unavailable,
    None,
    DecoderOwned {
        leading: u64,
        trailing: u64,
    },
    VorbisGranules,
    /// The backend applies verified trimming; raw skip values are not exposed.
    BackendOwned,
}

/// Canonical selected-stream descriptor, not a media-content hash. A change in
/// any exposed fact changes its complete, bounded fingerprint bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stream {
    pub backend: Backend,
    pub container: Container,
    pub codec: Codec,
    pub profile: u32,
    pub stream_id: u32,
    pub stream_index: u32,
    pub stream_count: u32,
    pub default_audio_count: u32,
    pub sample_rate: u32,
    pub channel_mask: u32,
    pub native: Native,
    pub total_kind: TotalKind,
    pub total_frames: Option<u64>,
    pub trim: Trim,
    pub timebase_num: u64,
    pub timebase_den: u64,
    pub capability_revision: u32,
    pub spec_revision: u64,
}
impl Stream {
    pub fn channels(&self) -> u16 {
        self.channel_mask.count_ones() as u16
    }
    pub fn validate(&self) -> Result<(), ProbeError> {
        let pair = match (self.container, self.codec) {
            (Container::Flac, Codec::Flac) => self.backend == Backend::OptionalFfmpeg,
            (Container::Wave | Container::Rf64 | Container::Aiff, Codec::Pcm)
            | (Container::Mp3, Codec::Mp3)
            | (Container::Vorbis, Codec::Vorbis) => self.backend == Backend::Symphonia,
            (Container::Adts, Codec::AacLc)
            | (Container::Mp4, Codec::AacLc | Codec::Alac)
            | (Container::Opus, Codec::Opus)
            | (Container::WavPack, Codec::WavPack) => self.backend == Backend::OptionalFfmpeg,
            _ => false,
        };
        let native = match self.native {
            Native::Integer {
                container_bits,
                valid_bits,
                ..
            } => (1..=32).contains(&container_bits) && (1..=container_bits).contains(&valid_bits),
            Native::F32 | Native::F64 => true,
        };
        if !pair
            || !native
            || !(1..=768_000).contains(&self.sample_rate)
            || crate::pcm::Layout::from_mask(self.channel_mask).is_err()
            || self.stream_count == 0
            || self.stream_count > 32
            || self.stream_index >= self.stream_count
            || self.default_audio_count > self.stream_count
            || self.capability_revision == 0
            || self.spec_revision == 0
            || self.timebase_num == 0
            || self.timebase_den == 0
            || (self.total_kind == TotalKind::Unknown) != self.total_frames.is_none()
            || self.total_frames.is_some_and(|v| v > i64::MAX as u64)
        {
            return Err(ProbeError::InvalidFacts);
        }
        Ok(())
    }
    pub fn fingerprint(&self) -> Result<Vec<u8>, ProbeError> {
        self.validate()?;
        let bytes =
            serde_json::to_vec(&(FORMAT_REVISION, self)).map_err(|_| ProbeError::InvalidFacts)?;
        if bytes.len() > MAX_FINGERPRINT_BYTES {
            return Err(ProbeError::Limit);
        }
        Ok(bytes)
    }
    pub fn text_coverage(&self) -> TextCoverage {
        match (self.container, self.codec, self.native) {
            (Container::Flac, Codec::Flac, Native::Integer { .. }) => TextCoverage::Policy3,
            (Container::Wave | Container::Rf64, Codec::Pcm, Native::Integer { .. }) => {
                TextCoverage::Policy3
            }
            _ => TextCoverage::Unavailable,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextCoverage {
    Policy3,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Facts {
    pub format_revision: u32,
    pub object_key: Vec<u8>,
    pub file_bytes: u64,
    pub modified_ns: i64,
    pub stream: Stream,
}
impl Facts {
    /// Accepted single-stream Symphonia profiles. The decoder's stream ID may
    /// be an Ogg serial, so keep it separate from the selected container index.
    pub fn from_symphonia(
        source: &IdentifiedSource,
        probe: &crate::decoder_core::ProbeResult,
    ) -> Result<Self, ProbeError> {
        use crate::decoder_core as d;
        if probe.decode_capability.availability != d::DecodeAvailability::Available {
            return Err(ProbeError::Unqualified);
        }
        if probe.identity.object_key != source.path_key
            || probe.identity.size != source.size
            || probe.identity.modification_ns != source.mtime_ns
        {
            return Err(ProbeError::SourceChanged);
        }
        let (container, codec) = match probe.stream.container {
            d::Container::Flac => return Err(ProbeError::Unqualified),
            d::Container::Wave => (Container::Wave, Codec::Pcm),
            d::Container::Rf64 => (Container::Rf64, Codec::Pcm),
            d::Container::Aiff => (Container::Aiff, Codec::Pcm),
            d::Container::Mp3 => (Container::Mp3, Codec::Mp3),
            d::Container::OggVorbis => (Container::Vorbis, Codec::Vorbis),
        };
        let native = match probe.stream.native {
            d::NativeEncoding::Integer {
                signed,
                container_bits,
                valid_bits,
            } => Native::Integer {
                signed,
                container_bits,
                valid_bits,
            },
            d::NativeEncoding::F32 => Native::F32,
            d::NativeEncoding::F64 => Native::F64,
        };
        let trim = match probe.stream.trim {
            d::Trim::NoDelayOrPadding => Trim::None,
            d::Trim::Unknown => Trim::Unavailable,
            d::Trim::VorbisGranules => Trim::VorbisGranules,
            d::Trim::DecoderOwned { leading, trailing } => Trim::DecoderOwned { leading, trailing },
        };
        Self::new(
            source,
            Stream {
                backend: Backend::Symphonia,
                container,
                codec,
                profile: 0,
                stream_id: probe.stream.stream_id,
                stream_index: 0,
                stream_count: 1,
                default_audio_count: 0,
                sample_rate: probe.stream.sample_rate,
                channel_mask: probe.stream.channel_mask,
                native,
                total_kind: if probe.stream.declared_frames.is_some() {
                    TotalKind::Declared
                } else {
                    TotalKind::Unknown
                },
                total_frames: probe.stream.declared_frames,
                trim,
                timebase_num: u64::from(probe.stream.time_base.numerator),
                timebase_den: u64::from(probe.stream.time_base.denominator),
                capability_revision: probe.capability_revision,
                spec_revision: probe.stream.revision,
            },
        )
    }
    pub fn new(source: &IdentifiedSource, stream: Stream) -> Result<Self, ProbeError> {
        let facts = Self {
            format_revision: FORMAT_REVISION,
            object_key: source.path_key.clone(),
            file_bytes: source.size,
            modified_ns: source.mtime_ns,
            stream,
        };
        facts.validate()?;
        Ok(facts)
    }
    pub fn validate(&self) -> Result<(), ProbeError> {
        // Current Windows filesystem identity keys are at most 40 bytes.
        if self.format_revision != FORMAT_REVISION
            || self.object_key.is_empty()
            || self.object_key.len() > 128
            || self.file_bytes > i64::MAX as u64
        {
            return Err(ProbeError::InvalidFacts);
        }
        self.stream.validate()
    }
    pub fn matches(&self, source: &IdentifiedSource) -> bool {
        self.object_key == source.path_key
            && self.file_bytes == source.size
            && self.modified_ns == source.mtime_ns
    }
    pub fn encode(&self) -> Result<Vec<u8>, ProbeError> {
        self.validate()?;
        let bytes = serde_json::to_vec(self).map_err(|_| ProbeError::InvalidFacts)?;
        if bytes.len() > MAX_FACT_BYTES {
            return Err(ProbeError::Limit);
        }
        Ok(bytes)
    }
    pub fn decode(bytes: &[u8]) -> Result<Self, ProbeError> {
        if bytes.is_empty() || bytes.len() > MAX_FACT_BYTES {
            return Err(ProbeError::Limit);
        }
        let result: Self = serde_json::from_slice(bytes).map_err(|_| ProbeError::InvalidFacts)?;
        result.validate()?;
        // Require the writer's canonical encoding as well as valid values.
        if result.encode()? != bytes {
            return Err(ProbeError::InvalidFacts);
        }
        Ok(result)
    }
    pub fn owned_bytes(&self) -> usize {
        std::mem::size_of::<Self>() + self.object_key.capacity()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeError {
    Unsupported,
    RuntimeUnavailable,
    Unqualified,
    Busy,
    Canceled,
    SourceChanged,
    Limit,
    Io,
    Backend,
    InvalidFacts,
}
impl fmt::Display for ProbeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Technical probe: {self:?}")
    }
}
impl std::error::Error for ProbeError {}

/// One bounded synchronous request client. The implementation must share the
/// application's active/retiring decoder gate, propagate cancellation during
/// I/O, and return only after actual original-owner retirement, including errors.
/// It must not block SQL/render or create an independent optional provider.
pub trait Probe: Send + Sync {
    fn probe(&self, source: &IdentifiedSource, cancel: &AtomicBool) -> Result<Facts, ProbeError>;

    /// Wait only before admission to the same serial provider. The allowance is
    /// shared by the original import/reread, and charges actual playback
    /// contention only. Other implementations retain their immediate errors.
    fn probe_when_available(
        &self,
        source: &IdentifiedSource,
        cancel: &AtomicBool,
        _remaining: &mut Duration,
        _observe: &mut dyn FnMut(ProbePhase),
    ) -> Result<Availability, ProbeError> {
        self.probe(source, cancel).map(Availability::Ready)
    }
}

pub const PLAYBACK_CONTENTION_GRACE: Duration = Duration::from_secs(2);
pub const PROBE_DELIVERY_GRACE: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProbeStopReason {
    #[default]
    None,
    AvailabilityExpired,
    DeliveryUnavailable,
    UserCancel,
    EngineClosing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProbePhase {
    Waiting,
    Running,
    Retiring(ProbeStopReason),
}

#[derive(Debug)]
pub enum Availability {
    Ready(Facts),
    Deferred(ProbeStopReason),
    UserCancelled,
    EngineClosing,
}
pub struct Unattached;
impl Probe for Unattached {
    fn probe(&self, _: &IdentifiedSource, cancel: &AtomicBool) -> Result<Facts, ProbeError> {
        if cancel.load(std::sync::atomic::Ordering::Acquire) {
            Err(ProbeError::Canceled)
        } else {
            Err(ProbeError::RuntimeUnavailable)
        }
    }
}
