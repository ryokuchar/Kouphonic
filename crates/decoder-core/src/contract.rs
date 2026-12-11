use std::{
    fmt, io,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

/// The application's existing verified source owner implements this bridge.
/// No path opener is provided by this crate. Implementations must retain the
/// admitted read-only handle, check identity before construction, and retire any
/// pending OS read before returning, including on cancellation or error.
pub trait AdmittedSource: Send + Sync {
    fn identity(&self) -> SourceIdentity;
    fn byte_len(&self) -> u64;
    /// Fill the complete bounded range, or return the original I/O error.
    /// Cancellation completion uses Interrupted with a requested token. Other
    /// errors (including Interrupted without cancellation) retain their cause.
    fn read_exact_at(
        &mut self,
        offset: u64,
        dst: &mut [u8],
        cancel: &Cancellation,
    ) -> io::Result<()>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceIdentity {
    /// Versioned opaque object key, not a path or a metadata-parser result.
    pub object_key: Vec<u8>,
    pub size: u64,
    pub modification_ns: i64,
}

#[derive(Clone, Default)]
pub struct Cancellation(Arc<AtomicBool>);
impl Cancellation {
    pub(crate) fn shared_flag(&self) -> Arc<AtomicBool> {
        self.0.clone()
    }
    /// Reuse the existing ReadOperation cancellation flag and completion owner.
    /// Final owned-source retirement only. Atomic uniqueness also refuses Weak
    /// handles, preventing a later upgrade from reviving this cancellation owner.
    pub fn final_lifetime_exclusive(&mut self)->bool{Arc::get_mut(&mut self.0).is_some()}
    pub fn flag(&self) -> &AtomicBool {
        &self.0
    }
    pub fn request(&self) {
        self.0.store(true, Ordering::Release);
    }
    pub fn is_requested(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
    pub fn check(&self) -> io::Result<()> {
        if self.is_requested() {
            Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Decode canceled",
            ))
        } else {
            Ok(())
        }
    }
}

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    Canceled,
    Limit(&'static str),
    /// Exact source-derived Vorbis allocation/work refusal, with typed units.
    VorbisResource(symphonia_codec_vorbis::resource::QuoteError),
    Unsupported(&'static str),
    CapabilityUnavailable(crate::CapabilityDecision),
    Invalid(&'static str),
    Backend(symphonia::core::errors::Error),
    StaleGeneration,
    Failed,
    WrongOutput,
    SeekOutOfRange,
    ConfigurationChanged,
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Self::VorbisResource(q) = self {
            let units = match q.kind {
                symphonia_codec_vorbis::resource::QuoteErrorKind::WorkLimit => {
                    "constructor/packet work visits"
                }
                symphonia_codec_vorbis::resource::QuoteErrorKind::SetupByteLimit => {
                    "encoded setup bytes"
                }
                _ => "requested allocator bytes",
            };
            return write!(
                f,
                "Vorbis {:?}: required {} {units}, allowed {:?}",
                q.kind, q.required, q.allowed
            );
        }
        if let Self::CapabilityUnavailable(decision) = self
            && let crate::DecodeAvailability::Unavailable(reason) = decision.availability
        {
            return f.write_str(reason.message());
        }
        write!(f, "{self:?}")
    }
}
impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            Self::Backend(e) => Some(e),
            _ => None,
        }
    }
}
impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Container {
    Flac,
    Wave,
    Rf64,
    Aiff,
    Mp3,
    OggVorbis,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeEncoding {
    Integer {
        signed: bool,
        container_bits: u8,
        valid_bits: u8,
    },
    F32,
    F64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Representation {
    I32,
    F32,
    F64,
}
impl NativeEncoding {
    pub fn representation(self) -> Representation {
        match self {
            Self::Integer { .. } => Representation::I32,
            Self::F32 => Representation::F32,
            Self::F64 => Representation::F64,
        }
    }
}

/// Channel order is increasing set-bit order of the standard WAVE speaker mask.
/// Back (bits 4/5) and side (bits 9/10) are distinct. Count-only layouts fail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamSpec {
    pub container: Container,
    pub sample_rate: u32,
    pub channel_mask: u32,
    pub channels: usize,
    pub native: NativeEncoding,
    /// Container declaration, checked against decoded counts at natural EOF.
    pub declared_frames: Option<u64>,
    /// No codec delay or padding for these lossless/PCM profiles. Symphonia is
    /// the trim owner; common processing must not subtract again.
    pub trim: Trim,
    pub time_base: Rational,
    pub stream_id: u32,
    pub revision: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trim {
    NoDelayOrPadding,
    /// Symphonia consumes packet trims exactly once. No amplitude-based trim.
    DecoderOwned {
        leading: u64,
        trailing: u64,
    },
    /// Retain decoded samples. Reliable encoder gapless metadata is absent.
    Unknown,
    /// Ogg granules define the retained range; final extent is observed at EOS.
    VorbisGranules,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rational {
    pub numerator: u32,
    pub denominator: u32,
}
impl Rational {
    /// Checked floor conversion. This never accumulates floating point seconds.
    pub fn ticks_to_frames(self, ticks: u64, rate: u32) -> Result<u64> {
        if self.numerator == 0 || self.denominator == 0 || rate == 0 {
            return Err(Error::Invalid("timebase"));
        }
        let n = u128::from(ticks) * u128::from(self.numerator) * u128::from(rate);
        u64::try_from(n / u128::from(self.denominator)).map_err(|_| Error::Limit("time conversion"))
    }
}
/// Captured caller fences, carried unchanged through every produced span.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Segment {
    pub source_generation: u64,
    pub decode_generation: u64,
    pub track_segment: u64,
    pub handoff_ticket: Option<u64>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresentationChunk {
    pub segment: Segment,
    pub stream_id: u32,
    pub spec_revision: u64,
    pub start_frame: u64,
    pub frames: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verification {
    Verified,
    Unavailable,
    NotWholeStreamAfterSeek,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct End {
    pub segment: Segment,
    pub observed_frames: u64,
    pub verification: Verification,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Read {
    Chunk(PresentationChunk),
    End(End),
}

/// Shared technical facts only; selected text remains the existing metadata
/// service's job and is never a source-admission credential.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProbeResult {
    pub identity: SourceIdentity,
    pub stream: StreamSpec,
    pub capability_revision: u32,
    /// Content facts remain available even when decoding is explicitly blocked.
    /// This is descriptive policy, never an admission token accepted by open.
    pub decode_capability: crate::CapabilityDecision,
    pub text_metadata: MetadataAvailability,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MetadataAvailability {
    NotProvidedByDecoder,
}

/// Backend-neutral serial worker surface. Output is caller-owned, and every
/// operation is fenced by the exact captured segment. Consumed/output clocks
/// are outside this interface. No resampler is selected or required here.
pub trait DecodeSession: Send {
    fn spec(&self) -> &StreamSpec;
    fn identity(&self) -> &SourceIdentity;
    fn segment(&self) -> Segment;
    fn position(&self) -> u64;
    fn read(&mut self, expected: Segment, output: Output<'_>) -> Result<Read>;
    /// Backends without a direct bridge refuse a different first destination.
    /// A caller must never implement this by reading into an app-owned f32 buffer
    /// and then widening under ForceF64.
    fn read_precision(
        &mut self,
        expected: Segment,
        policy: crate::Precision,
        output: Output<'_>,
    ) -> Result<Read> {
        if policy.select(self.spec().native) != self.spec().native.representation() {
            return Err(Error::WrongOutput);
        }
        self.read(expected, output)
    }
    fn seek(
        &mut self,
        expected: Segment,
        target: u64,
        new_generation: u64,
    ) -> Result<crate::SeekReceipt>;
}

/// Interleaved caller-owned reusable storage. Integer samples widen losslessly
/// to signed MSB-aligned i32; source signedness/container/valid bits remain in
/// StreamSpec. No integer or f64 sample passes through f32.
pub enum Output<'a> {
    I32(&'a mut [i32]),
    F32(&'a mut [f32]),
    F64(&'a mut [f64]),
}
impl Output<'_> {
    pub(crate) fn shape(&self) -> (Representation, usize) {
        match self {
            Self::I32(v) => (Representation::I32, v.len()),
            Self::F32(v) => (Representation::F32, v.len()),
            Self::F64(v) => (Representation::F64, v.len()),
        }
    }
}

pub const MAX_READ_BYTES: usize = 32 * 1024;
pub const MAX_PACKET_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_FRAME_FRAMES: usize = 65_535;
pub const MAX_OUTPUT_FRAMES: usize = 4096;
/// The 18 named standard WAVE positions, in increasing mask-bit order.
pub const MAX_POSITIONED_CHANNELS: usize = 18;
pub const WAVE_POSITION_MASK: u32 = 0x3ffff;
/// Preserve the existing integer native-borrow backing allocation. Wider
/// positioned sources use fewer frames per callback, never a larger scratch.
pub const MAX_NATIVE_SAMPLES: usize = MAX_OUTPUT_FRAMES * 8;
pub const MAX_HEADER_BYTES: u64 = 256 * 1024;
pub const MAX_SEEK_READ_BYTES: u64 = 32 * 1024 * 1024;
