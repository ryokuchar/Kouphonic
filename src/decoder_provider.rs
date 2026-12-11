//! Application provider bridge used by the original playback and probe owners.
//! Optional FFmpeg requires explicit, original-startup runtime admission.
//! All operations are serial worker/setup work; native borrows never reach render.
#[path = "decoder_provider/adts_envelope.rs"]
mod adts_envelope;
#[allow(dead_code)]
#[path = "decoder_provider/adts_framing.rs"]
mod adts_framing;
#[path = "decoder_provider/adts_pce_capture.rs"]
mod adts_pce_capture;
#[path = "decoder_provider/diagnostic_text.rs"]
mod diagnostic_text;
pub(crate) use source_resources::clone_observation;
#[path = "decoder_provider/ffmpeg.rs"]
pub(crate) mod ffmpeg;
#[path = "decoder_provider/header_gain.rs"]
mod header_gain;
#[path = "decoder_provider/io.rs"]
mod io;
#[cfg(test)]
macro_rules! application_reservation_tests {
    ($($item:item)*) => { $($item)* };
}
#[path = "decoder_provider/native_reservation.rs"]
mod native_reservation;
#[path = "decoder_provider/source_guard.rs"]
mod source_guard;
#[path = "decoder_provider/source_resources.rs"]
pub(crate) mod source_resources;
mod lease_storage;
mod entry_retirement;
#[path = "decoder_provider/symphonia.rs"]
mod symphonia;
use crate::{
    import_source::{self, IdentifiedSource},
    pcm,
    playback::{output_policy as policy, typed_transport as transport},
    processing,
};
use decode::AdmittedSource;
pub use ffmpeg::{NativeDiagnostic, OptionalCompletion, OptionalFacts, OptionalRuntime};
#[cfg(feature="external-startup-verification")]
pub use ffmpeg::preparation::diagnostic::run as external_preparation_diagnostic;
#[cfg(feature="native-owner-hooks")]
pub use ffmpeg::native_final::run as native_final_diagnostic;
#[cfg(feature="native-owner-hooks")]
pub use ffmpeg::native_final::entry_split::run as native_entry_retirement_diagnostic;
#[cfg(feature="native-owner-hooks")]
pub use ffmpeg::native_final::preactivation::run as native_preactivation_diagnostic;
#[cfg(feature="native-owner-hooks")]
pub use ffmpeg::native_final::task::run as native_task_retirement_diagnostic;
#[cfg(feature="native-owner-hooks")]
pub use ffmpeg::native_final::publication::run as native_init_attachments_diagnostic;
#[cfg(feature="native-owner-hooks")]
pub use ffmpeg::native_final::continuation::run as native_continuation_diagnostic;
#[cfg(feature="native-owner-hooks")]
pub use ffmpeg::native_final::preflight::run as native_source_preflight_diagnostic;
/// Setup/evidence only. A copied report never retains or releases native state.
pub fn optional_native_resource_accounting() -> serde_json::Value {
    ffmpeg::resource_accounting()
}
/// Read-only core-source owner layouts and persistent process-cache facts.
/// The original constructor reservation and source lifecycle retain authority.
pub fn core_source_resource_accounting() -> serde_json::Value {
    symphonia::resource_accounting()
}
// One original application provider's opened source permit survives retire()
// until the same source Box drops. Core's boxed FileSource is separate; native
// callbacks contain their FileSource and keep their own admitted owner quote.
// The application serial probe/worker gate supplies the simultaneous-owner
// proof. This is not a global decoder singleton or an external API quota.
/// One process-wide original optional-native ledger, including its maximum
/// inline pending Quote. No heap owner is duplicated by snapshot reports.
pub(crate) const NATIVE_PHASE_LEDGER_ROOT_BYTES: usize = native_reservation::STATIC_LEDGER_BYTES;
pub(crate) const SOURCE_WRAPPER_ROOT_BYTES: usize = {
    let core = symphonia::SOURCE_BOX_BYTES + std::mem::size_of::<io::FileSource>();
    if core > ffmpeg::SOURCE_BOX_BYTES {
        core
    } else {
        ffmpeg::SOURCE_BOX_BYTES
    }
};
// All six selected non-SIMD tables survive decoder retirement. An enclosing
// ledger can reserve this full heap backing once, then use codec owner_peak
// without adding newly cold table bytes again. Static controls/TLS are separate.
pub(crate) const CORE_FFT_PROCESS_HEAP_ROOT_BYTES: usize = 16_128;
/// Three registered entries' four Arc backings, excluding contained handles and
/// nested strings/keys/source data. One original application provider family.
pub(crate) const REGISTERED_SOURCE_ENTRY_BACKING_ROOT_BYTES: usize =
    source_resources::REGISTERED_ENTRY_BACKING_ROOT_BYTES;
/// Full retained diagnostic String envelope, separate from the four Arc backings.
/// One bounded first error per registered slot for the provider family lifetime.
pub(crate) const REGISTERED_SOURCE_DIAGNOSTIC_ROOT_BYTES: usize =
    source_resources::REGISTERED_DIAGNOSTIC_ROOT_BYTES;
/// Existing bounded formatter's maximum final String request, without inline
/// Diagnostic/String handles. A caller must supply its own original-slot count.
pub(crate) const DIAGNOSTIC_DETAIL_REQUESTED_MAX_BYTES: usize = diagnostic_text::BYTES;
use kouphonic_decoder_core as decode;
use source_guard::SourceGuard;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::{cell::RefCell, rc::Rc};
use transport::worker::{self, ChunkConsumer, ReadFailure, ReadStatus, SourceFence};

pub const MAX_REGISTERED: usize = 3;
pub const MAX_CHUNK_FRAMES: usize = 512;
static NEXT_SOURCE: AtomicU64 = AtomicU64::new(0);
const MAX_MP4_PREFIX_BOXES: usize = 64;
// Retain the established budget for a 12-byte caller prefix and duplicate
// extended-size bytes: 12 + 8 + (64 - 1) * 16 = 1,028 callback bytes.
// Production BMFF recognition now acquires ten initial bytes (1,026 maximum).
const MAX_MP4_PREFIX_BYTES: u64 = 12 + 8 + (MAX_MP4_PREFIX_BOXES as u64 - 1) * 16;

/// Recognize bounded ISO-BMFF box structure before backend/profile admission.
/// Padding can precede ftyp/moov/mdat. Sizes are absolute checked extents; no
/// payload scan, extension hint, signature search or decode-error fallback.
fn mp4_prefix(
    length: u64,
    first: &[u8],
    mut read: impl FnMut(u64, &mut [u8]) -> Result<()>,
) -> Result<bool> {
    // Bytes 4..8 are RIFF/FORM size fields and may spell a valid BMFF tag.
    // Decisive original-container signatures win before this weaker candidate
    // test. A later decoder error is never a reason to retry another backend.
    let decisive = first.starts_with(b"fLaC")
        || first.starts_with(b"wvpk")
        || first.starts_with(b"OggS")
        || first.starts_with(b"ID3")
        || (first.len() >= 2 && first[0] == 0xff && first[1] & 0xe0 == 0xe0)
        || (first.len() >= 12
            && ((matches!(&first[..4], b"RIFF" | b"RF64") && &first[8..12] == b"WAVE")
                || (&first[..4] == b"FORM" && matches!(&first[8..12], b"AIFF" | b"AIFC"))));
    if decisive
        || first.len() < 8
        || !matches!(
            &first[4..8],
            b"ftyp" | b"moov" | b"mdat" | b"free" | b"skip" | b"wide"
        )
    {
        return Ok(false);
    }
    let malformed = || {
        failure(
            transport::SourceFault::Malformed,
            Cause::Malformed,
            "Malformed MP4 recognition box extent",
        )
    };
    let bounded = || {
        failure(
            transport::SourceFault::ResourceLimit,
            Cause::Limit,
            "MP4 recognition exceeds header-read or 64-box budget",
        )
    };
    let mut at = 0u64;
    let mut work = first.len() as u64;
    for index in 0..MAX_MP4_PREFIX_BOXES {
        let mut header = [0u8; 8];
        if index == 0 {
            header.copy_from_slice(&first[..8]);
        } else {
            if at.checked_add(8).is_none_or(|end| end > length) {
                return Err(malformed());
            }
            work = work.checked_add(8).ok_or_else(bounded)?;
            if work > MAX_MP4_PREFIX_BYTES {
                return Err(bounded());
            }
            read(at, &mut header)?;
        }
        let size32 = u32::from_be_bytes(header[..4].try_into().unwrap());
        let (size, header_bytes) = match size32 {
            0 => (length.checked_sub(at).ok_or_else(malformed)?, 8),
            1 => {
                let extended_at = at.checked_add(8).ok_or_else(malformed)?;
                if extended_at.checked_add(8).is_none_or(|end| end > length) {
                    return Err(malformed());
                }
                work = work.checked_add(8).ok_or_else(bounded)?;
                if work > MAX_MP4_PREFIX_BYTES {
                    return Err(bounded());
                }
                let mut extended = [0; 8];
                read(extended_at, &mut extended)?;
                (u64::from_be_bytes(extended), 16)
            }
            size => (u64::from(size), 8),
        };
        let end = at.checked_add(size).ok_or_else(malformed)?;
        if size < header_bytes || end > length {
            return Err(malformed());
        }
        match &header[4..8] {
            b"ftyp" => {
                if size < header_bytes + 8 || !(size - header_bytes).is_multiple_of(4) {
                    return Err(malformed());
                }
                return Ok(true);
            }
            b"moov" | b"mdat" => return Ok(true),
            // Once the initial box signature identified a BMFF candidate,
            // unknown/vendor top-level boxes are opaque checked extents too.
            // Follow their declared boundary; never search inside their payload.
            _ => {
                if end == length {
                    return Err(failure(
                        transport::SourceFault::Unsupported,
                        Cause::Unsupported,
                        "MP4 prefix has no following container anchor",
                    ));
                }
                at = end;
            }
        }
    }
    Err(bounded())
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OptionalFormat {
    NativeFlac,
    Mp4Audio,
    AdtsAac,
    OggOpus,
    WavPack,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Availability {
    Symphonia,
    OptionalFfmpeg(OptionalFormat),
    /// Recognition is not profile admission. No pending backend is invoked.
    PendingOptionalFfmpeg(OptionalFormat),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    Io,
    Canceled,
    CapabilityPending,
    Unsupported,
    Malformed,
    Backend,
    ConfigurationChanged,
    Limit,
    Seek,
    Stale,
    Retired,
    Consumer,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub cause: Cause,
    pub os_code: Option<i32>,
    /// Bounded original cause text; never contains a source path supplied here.
    pub detail: String,
}
#[derive(Clone, Debug)]
pub struct Error {
    pub fault: transport::SourceFault,
    pub diagnostic: Diagnostic,
}
pub type Result<T> = std::result::Result<T, Error>;
fn failure(fault: transport::SourceFault, cause: Cause, text: impl std::fmt::Display) -> Error {
    Error {
        fault,
        diagnostic: Diagnostic {
            cause,
            os_code: None,
            detail: diagnostic_text::bounded(text),
        },
    }
}
#[cfg(all(test, windows))]
#[path = "../dev/tests/support/provider_bounded_diagnostic_20261103.rs"]
mod bounded_diagnostic_controls;
fn io_error(e: std::io::Error) -> Error {
    if e.raw_os_error().is_none()
        && matches!(
            e.kind(),
            std::io::ErrorKind::UnexpectedEof | std::io::ErrorKind::InvalidData
        )
    {
        return failure(transport::SourceFault::Malformed, Cause::Malformed, e);
    }
    let mut error = failure(
        e.raw_os_error().map_or(
            transport::SourceFault::Internal,
            transport::SourceFault::ReadIo,
        ),
        Cause::Io,
        &e,
    );
    error.diagnostic.os_code = e.raw_os_error();
    error
}
fn decode_error(e: decode::Error) -> Error {
    use transport::SourceFault as F;
    let e = match e {
        decode::Error::Io(error) => return io_error(error),
        other => other,
    };
    let (fault, cause) = match &e {
        decode::Error::Io(_) => unreachable!("I/O error handled above"),
        decode::Error::Canceled => (F::Canceled, Cause::Canceled),
        decode::Error::Limit(_) => (F::ResourceLimit, Cause::Limit),
        decode::Error::VorbisResource(q) => {
            use decode::resources::VorbisQuoteErrorKind as K;
            match q.kind {
                K::Canceled => (F::Canceled, Cause::Canceled),
                K::InvalidHeader
                | K::InvalidExtent
                | K::InvalidOrderedRun
                | K::InvalidTree
                | K::InvalidLookup => (F::Malformed, Cause::Malformed),
                K::UnsupportedZeroDimensionVq => (F::Unsupported, Cause::Unsupported),
                K::ConstructionMismatch => (F::Internal, Cause::Backend),
                _ => (F::ResourceLimit, Cause::Limit),
            }
        }
        decode::Error::Unsupported(_) => (F::Unsupported, Cause::Unsupported),
        decode::Error::CapabilityUnavailable(_) => {
            (F::RuntimeUnavailable, Cause::CapabilityPending)
        }
        decode::Error::ConfigurationChanged => (F::SourceChanged, Cause::ConfigurationChanged),
        decode::Error::StaleGeneration => (F::SourceChanged, Cause::Stale),
        decode::Error::SeekOutOfRange => (F::SeekLimit, Cause::Seek),
        decode::Error::Invalid(_) => (F::Malformed, Cause::Malformed),
        decode::Error::Backend(_) => (F::Malformed, Cause::Backend),
        decode::Error::Failed | decode::Error::WrongOutput => (F::Internal, Cause::Backend),
    };
    failure(fault, cause, e)
}
fn stale() -> Error {
    failure(
        transport::SourceFault::SourceChanged,
        Cause::Stale,
        "Stale provider binding",
    )
}
fn check_observation(expected: &IdentifiedSource) -> Result<()> {
    let now = import_source::identify(&expected.path).map_err(io_error)?;
    if now.path_key != expected.path_key
        || now.path_bytes != expected.path_bytes
        || now.size != expected.size
        || now.mtime_ns != expected.mtime_ns
    {
        return Err(stale());
    }
    Ok(())
}

/// The deny-write/delete handle binds the admitted object. Check its metadata
/// without reopening a path; filesystem stability does not prove membership.
fn check_pinned(file: &std::fs::File, expected: &IdentifiedSource) -> Result<()> {
    let metadata = file.metadata().map_err(io_error)?;
    if !metadata.is_file() || metadata.len() != expected.size {
        return Err(stale());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        let nanos = (i128::from(metadata.last_write_time()) - 116_444_736_000_000_000) * 100;
        if nanos != i128::from(expected.mtime_ns) {
            return Err(stale());
        }
    }
    Ok(())
}
fn recognition_read(
    source: &mut io::FileSource,
    offset: u64,
    dst: &mut [u8],
    cancel: &decode::Cancellation,
) -> Result<()> {
    if cancel.is_requested() {
        return Err(failure(
            transport::SourceFault::Canceled,
            Cause::Canceled,
            "Canceled content inspection",
        ));
    }
    if offset
        .checked_add(dst.len() as u64)
        .is_none_or(|end| end > source.observation.size)
    {
        return Err(failure(
            transport::SourceFault::Malformed,
            Cause::Malformed,
            "Truncated recognized content extent",
        ));
    }
    #[cfg(test)]
    D12_RECOGNITION_READS.with(|reads| reads.borrow_mut().push((offset, dst.len())));
    source.read_exact_at(offset, dst, cancel).map_err(|e| {
        if e.kind() == std::io::ErrorKind::Interrupted && cancel.is_requested() {
            failure(
                transport::SourceFault::Canceled,
                Cause::Canceled,
                "Canceled content inspection",
            )
        } else {
            io_error(e)
        }
    })
}
#[cfg(test)]
thread_local! { static D12_RECOGNITION_READS: RefCell<Vec<(u64, usize)>> = const { RefCell::new(Vec::new()) }; }
#[cfg(test)]
#[path = "../dev/tests/support/decoder_provider_adts_recognition_20261102.rs"]
mod d12_recognition;
/// Inspected content and pinned object. Private fields prevent forged capability admission.
pub struct Inspection {
    observation: IdentifiedSource,
    file: Arc<std::fs::File>,
    availability: Availability,
    probe: Option<decode::ProbeResult>,
    spec: Option<pcm::StreamSpec>,
    optional: Option<OptionalFacts>,
    header_gain: Option<crate::eq_contract::HeaderGainFacts>,
    opus_origin: Option<header_gain::Observation>,
    adts_origin: Option<adts_envelope::Observation>,
    adts_pce: Option<adts_pce_capture::Expected>,
}
impl Inspection {
    pub fn seek_supported(&self)->bool{self.optional.map_or(self.spec.is_some(),|f|f.seek_supported)}
    pub fn availability(&self) -> Availability {
        self.availability
    }
    pub fn spec(&self) -> Option<pcm::StreamSpec> {
        self.spec
    }
    /// Original trim/timebase/precision facts, independent of mapped processing storage.
    pub fn technical(&self) -> Option<&decode::ProbeResult> {
        self.probe.as_ref()
    }
    pub fn optional_technical(&self) -> Option<OptionalFacts> {
        self.optional
    }
    /// Probe-selected decoder facts on this still-pinned source. Playback open
    /// rechecks the same facts before publishing PCM; no peak basis is inferred.
    pub fn header_gain_facts(&self) -> Option<&crate::eq_contract::HeaderGainFacts> {
        self.header_gain.as_ref()
    }
}
/// Content recognition uses the verified lease, never a filename extension or decoder error fallback.
pub fn inspect(observation: IdentifiedSource, cancel: decode::Cancellation) -> Result<Inspection> {
    let file = Arc::new(import_source::open_verified_overlapped(&observation).map_err(io_error)?);
    let mut source =
        io::FileSource::new(file.clone(), source_resources::clone_observation(&observation)?, None).map_err(io_error)?;
    let mut header = [0; 12];
    // An ID3 envelope has exactly ten header bytes. Do not read two opaque
    // body bytes merely to satisfy RIFF/FORM/BMFF recognizers.
    let mut n = observation.size.min(10) as usize;
    recognition_read(&mut source, 0, &mut header[..n], &cancel)?;
    let mut adts_origin = None;
    let tagged = if header.starts_with(b"ID3") {
        let tag = match decode::source_envelope::parse_header(&header[..n], observation.size)
            .map_err(adts_envelope::error)?
        {
            decode::source_envelope::Acquisition::Verified(envelope) => envelope,
            decode::source_envelope::Acquisition::FooterRequired(pending) => {
                let mut footer = [0; 10];
                recognition_read(&mut source, pending.footer_offset(), &mut footer, &cancel)?;
                decode::source_envelope::verify_footer(pending, &footer)
                    .map_err(adts_envelope::error)?
            }
        };
        let mut first = [0; 7];
        recognition_read(&mut source, tag.audio_start(), &mut first, &cancel)?;
        if adts_envelope::looks_adts(&first) {
            adts_origin = Some(
                decode::source_envelope::Observation::id3(tag, &first)
                    .map_err(adts_envelope::error)?,
            );
            true
        } else {
            false
        }
    } else {
        // Only RIFF/FORM recognition needs bytes 10..12. Other signatures
        // fit in this acquired prefix; do not issue another physical read for
        // opaque payload bytes. Backend/profile admission remains independent.
        let remaining = if matches!(&header[..4], b"RIFF" | b"RF64" | b"FORM") {
            observation.size.min(header.len() as u64) as usize - n
        } else {
            0
        };
        if remaining != 0 {
            recognition_read(
                &mut source,
                n as u64,
                &mut header[n..n + remaining],
                &cancel,
            )?;
            n += remaining;
        }
        false
    };
    let optional = if tagged {
        Some(OptionalFormat::AdtsAac)
    } else if header.starts_with(b"fLaC") {
        Some(OptionalFormat::NativeFlac)
    } else if mp4_prefix(observation.size, &header[..n], |offset, dst| {
        recognition_read(&mut source, offset, dst, &cancel)
    })? {
        Some(OptionalFormat::Mp4Audio)
    } else if header.starts_with(b"wvpk") {
        Some(OptionalFormat::WavPack)
    } else if adts_envelope::looks_adts(&header[..n]) {
        adts_origin = Some(
            decode::source_envelope::Observation::raw(&header[..n], observation.size)
                .map_err(adts_envelope::error)?,
        );
        Some(OptionalFormat::AdtsAac)
    } else if header.starts_with(b"OggS") {
        let mut h = [0; 27];
        // Complete the fixed Ogg header from this same pinned acquisition;
        // the already-observed recognition prefix needs no duplicate read.
        h[..n].copy_from_slice(&header[..n]);
        recognition_read(&mut source, n as u64, &mut h[n..], &cancel)?;
        let offset = 27 + u64::from(h[26]);
        let mut packet = [0; 8];
        recognition_read(&mut source, offset, &mut packet, &cancel)?;
        (packet == *b"OpusHead").then_some(OptionalFormat::OggOpus)
    } else {
        None
    };
    let adts_pce = adts_origin
        .map(|origin| {
            adts_envelope::acquire_pce(origin, |offset, bytes| {
                recognition_read(&mut source, offset, bytes, &cancel)
            })
        })
        .transpose()?
        .flatten();
    let availability =
        optional.map_or(Availability::Symphonia, Availability::PendingOptionalFfmpeg);
    let probe = if optional.is_none() {
        Some(decode::probe(Box::new(source), cancel).map_err(decode_error)?)
    } else {
        None
    };
    if let Some(p) = &probe
        && p.decode_capability.availability != decode::DecodeAvailability::Available
    {
        return Err(failure(
            transport::SourceFault::RuntimeUnavailable,
            Cause::CapabilityPending,
            "Decoder capability is unavailable",
        ));
    }
    let spec = probe.as_ref().map(|p| map_spec(&p.stream)).transpose()?;
    check_observation(&observation)?;
    Ok(Inspection {
        observation,
        file,
        availability,
        probe,
        spec,
        optional: None,
        header_gain: None,
        opus_origin: None,
        adts_origin,
        adts_pce,
    })
}
#[cfg(test)]
#[path = "../dev/tests/support/decoder_provider_mp4_recognition.rs"]
mod mp4_recognition;
#[cfg(test)]
#[path = "../dev/tests/support/format_recognition_20261109.rs"]
mod format_recognition_controls;
fn map_spec(s: &decode::StreamSpec) -> Result<pcm::StreamSpec> {
    let native = match s.native {
        decode::NativeEncoding::Integer {
            signed,
            container_bits,
            valid_bits,
        } => pcm::NativeSample::Integer(
            pcm::IntegerSpec::new(container_bits, valid_bits, signed, pcm::Alignment::Left)
                .map_err(|_| stale())?,
        ),
        decode::NativeEncoding::F32 => pcm::NativeSample::F32,
        decode::NativeEncoding::F64 => pcm::NativeSample::F64,
    };
    let spec = pcm::StreamSpec {
        rate: s.sample_rate,
        layout: pcm::Layout::from_mask(s.channel_mask).map_err(|_| stale())?,
        native,
        organization: if matches!(native, pcm::NativeSample::Integer(_)) {
            pcm::Organization::Interleaved
        } else {
            pcm::Organization::Planar
        },
        exact_presentation_total: s.declared_frames,
        trim_owner: pcm::TrimOwner::Symphonia,
        trim: match s.trim {
            decode::Trim::Unknown => pcm::TrimStatus::Unavailable,
            decode::Trim::DecoderOwned { leading, trailing } => {
                pcm::TrimStatus::Verified { leading, trailing }
            }
            decode::Trim::VorbisGranules => pcm::TrimStatus::Unavailable,
            decode::Trim::NoDelayOrPadding => pcm::TrimStatus::Verified {
                leading: 0,
                trailing: 0,
            },
        },
        timebase: pcm::Rational::new(
            u64::from(s.time_base.numerator),
            u64::from(s.time_base.denominator),
        )
        .map_err(|_| stale())?,
        revision: s.revision,
    };
    spec.validate().map_err(|_| stale())?;
    if spec.layout.channels() != s.channels {
        return Err(stale());
    }
    Ok(spec)
}

/// External SQL/intent authority. Implement on the serial owner, never render.
/// Supplied revisions are observations, not self-authenticating credentials.
pub trait Authority {
    /// Final owner consumption only. Unknown authority families conservatively refuse.
    fn final_lifetime_exclusive(&mut self)->bool{false}
    fn validate(&mut self, segment: &worker::Segment) -> Result<()>;
}
/// Shared only on the serial worker. No authority reaches render; reentrancy
/// fails closed rather than panicking or blocking on an owner mutex.
fn validate_authority<A: Authority>(
    authority: &RefCell<A>,
    segment: &worker::Segment,
) -> Result<()> {
    authority
        .try_borrow_mut()
        .map_err(|_| {
            failure(
                transport::SourceFault::Internal,
                Cause::Stale,
                "Authority validation is already borrowed",
            )
        })?
        .validate(segment)
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub source_generation: u64,
    pub session: u64,
    pub output_epoch: u64,
    pub device_generation: u64,
    pub settings_revision: u64,
    pub track_segment: u64,
    pub handoff_ticket: u64,
    pub decode_generation: u64,
    pub membership_revision: u64,
    pub query_revision: u64,
}
struct Entry {
    inspected: Inspection,
    segment: worker::Segment,
    diagnostic: Arc<Mutex<Option<Diagnostic>>>,
    completion: Arc<Mutex<Option<decode::End>>>,
    optional_completion: Arc<Mutex<Option<OptionalCompletion>>>,
    header_gain: Arc<Mutex<Option<crate::eq_contract::HeaderGainFacts>>>,
}
pub struct DecoderProvider<A: Authority> {
    authority: Rc<RefCell<A>>,
    entries: [Option<Entry>; MAX_REGISTERED],
    active: Arc<AtomicBool>,
    runtime: Arc<OptionalRuntime>,
}
impl<A: Authority> DecoderProvider<A> {
    pub fn new(authority: A) -> Self {
        Self::with_runtime(
            authority,
            OptionalRuntime::unavailable("Application startup admission is not attached"),
        )
    }
    pub fn with_runtime(authority: A, runtime: Arc<OptionalRuntime>) -> Self {
        Self {
            authority: Rc::new(RefCell::new(authority)),
            entries: [None, None, None],
            active: Arc::new(AtomicBool::new(false)),
            runtime,
        }
    }
    /// Technical optional probing can construct a decoder. Serialize it with
    /// every active/retiring Source on this one application provider.
    pub fn inspect(
        &mut self,
        observation: IdentifiedSource,
        cancel: decode::Cancellation,
    ) -> Result<Inspection> {
        #[cfg(feature="native-owner-hooks")]
        if ffmpeg::native_final::task::active(){return ffmpeg::native_final::task::inspect(observation,cancel);}
        let mut inspected = inspect(observation, cancel.clone())?;
        let Availability::PendingOptionalFfmpeg(format) = inspected.availability else {
            return Ok(inspected);
        };
        self.runtime.require()?;
        self.active
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| {
                failure(
                    transport::SourceFault::ResourceLimit,
                    Cause::Limit,
                    "A decoder source is still owned",
                )
            })?;
        let permit = Permit(self.active.clone());
        #[cfg(feature="native-owner-hooks")]
        let native_file=if ffmpeg::native_final::publication::active()||ffmpeg::native_final::continuation::active(){
            let fresh=Arc::new(import_source::open_verified_overlapped(&inspected.observation).map_err(io_error)?);
            std::mem::replace(&mut inspected.file,fresh)
        }else{inspected.file.clone()};
        #[cfg(not(feature="native-owner-hooks"))]
        let native_file={let fresh=Arc::new(import_source::open_verified_overlapped(&inspected.observation).map_err(io_error)?);std::mem::replace(&mut inspected.file,fresh)};
        let source =
            io::FileSource::new(native_file, source_resources::clone_observation(&inspected.observation)?, None)
                .map_err(io_error)?;
        let (facts, header_gain, opus_origin, adts_origin) = ffmpeg::probe_with_pce(
            self.runtime.clone(),
            source,
            cancel,
            format,
            inspected.adts_origin,
            inspected.adts_pce,
        )?;
        #[cfg(not(feature="native-owner-hooks"))]
        if facts.codec==kouphonic_ffmpeg_abi::CODEC_OPUS&&header_gain.is_none(){
            return Err(failure(transport::SourceFault::Unsupported,Cause::Unsupported,
                "Opus header/profile is outside the bound application policy"));
        }
        if !ffmpeg::matches_format(facts, format) {
            return Err(stale());
        }
        inspected.spec = Some(facts.spec()?);
        inspected.optional = Some(facts);
        inspected.header_gain = header_gain;
        inspected.opus_origin = opus_origin;
        inspected.adts_origin = adts_origin;
        inspected.availability = Availability::OptionalFfmpeg(format);
        drop(permit);
        Ok(inspected)
    }
    pub fn register(
        &mut self,
        inspected: Inspection,
        stamp: Stamp,
        decision: policy::Decision,
    ) -> Result<worker::Segment> {
        if matches!(
            inspected.availability,
            Availability::PendingOptionalFfmpeg(_)
        ) {
            return Err(failure(
                transport::SourceFault::RuntimeUnavailable,
                Cause::CapabilityPending,
                "Optional FFmpeg profile remains gated; no backend invoked",
            ));
        }
        let spec = inspected.spec.ok_or_else(stale)?;
        let stream = if let Some(facts) = inspected.optional {
            self.runtime.require()?;
            facts.stream_index
        } else {
            inspected.probe.as_ref().ok_or_else(stale)?.stream.stream_id
        };
        if decision.source
            != (policy::Source {
                rate: spec.rate,
                layout: spec.layout,
                native: spec.native,
            })
            || stamp.decode_generation == 0
            || stamp.source_generation == 0
            || stamp.session == 0
            || stamp.output_epoch == 0
            || stamp.track_segment == 0
            || stamp.settings_revision == 0
            || stamp.device_generation != decision.endpoint.generation
        {
            return Err(stale());
        }
        let slot = self
            .entries
            .iter()
            .position(Option::is_none)
            .ok_or_else(|| {
                failure(
                    transport::SourceFault::ResourceLimit,
                    Cause::Limit,
                    "Provider registry is full",
                )
            })?;
        let source = u128::from(
            NEXT_SOURCE
                .try_update(Ordering::AcqRel, Ordering::Acquire, |old| {
                    old.checked_add(1)
                })
                .map_err(|_| stale())?
                + 1,
        );
        let segment = worker::Segment {
            spec,
            identity: pcm::Identity {
                source,
                stream,
                source_generation: stamp.source_generation,
                session: stamp.session,
                spec_revision: spec.revision,
                output_epoch: stamp.output_epoch,
                device_generation: stamp.device_generation,
                settings_revision: stamp.settings_revision,
                segment: stamp.track_segment,
                handoff_ticket: stamp.handoff_ticket,
            },
            decision,
            membership_revision: stamp.membership_revision,
            query_revision: stamp.query_revision,
            lossless_integer: inspected
                .optional
                .map_or(matches!(spec.native, pcm::NativeSample::Integer(_)), |f| {
                    f.lossless_integer()
                }),
            decode_generation: stamp.decode_generation,
        };
        validate_authority(&self.authority, &segment)?;
        let stored_segment = source_resources::clone_segment(&segment)?;
        self.entries[slot] = Some(Entry {
            inspected,
            segment: stored_segment,
            diagnostic: Arc::new(Mutex::new(None)),
            completion: Arc::new(Mutex::new(None)),
            optional_completion: Arc::new(Mutex::new(None)),
            header_gain: Arc::new(Mutex::new(None)),
        });
        Ok(segment)
    }
    fn entry(&self, s: &worker::Segment) -> Result<&Entry> {
        self.entries
            .iter()
            .flatten()
            .find(|e| {
                e.segment.identity == s.identity
                    && e.segment.spec == s.spec
                    && e.segment.decision == s.decision
                    && e.segment.decode_generation == s.decode_generation
                    && e.segment.query_revision == s.query_revision
                    && e.segment.membership_revision == s.membership_revision
                    && e.segment.lossless_integer == s.lossless_integer
            })
            .ok_or_else(stale)
    }
    /// Original errors remain available beside the bounded registry, without log I/O.
    pub fn diagnostic(&self, identity: pcm::Identity) -> Option<Diagnostic> {
        self.entries
            .iter()
            .flatten()
            .find(|e| e.segment.identity == identity)
            .and_then(|e| e.diagnostic.lock().ok()?.clone())
    }
    /// Exact decoder terminal status, including unavailable/after-seek verification.
    /// This is produced EOF, never device consumption or a DB update.
    pub fn completion(&self, identity: pcm::Identity) -> Option<decode::End> {
        self.entries
            .iter()
            .flatten()
            .find(|e| e.segment.identity == identity)
            .and_then(|e| e.completion.lock().ok()?.clone())
    }
    /// Terminal native facts may become known only at EOF. They do not rewrite
    /// the immutable captured spec or imply device consumption.
    pub fn optional_completion(&self, identity: pcm::Identity) -> Option<OptionalCompletion> {
        self.entries
            .iter()
            .flatten()
            .find(|e| e.segment.identity == identity)
            .and_then(|e| *e.optional_completion.lock().ok()?)
    }
    /// Actually initialized decoder facts, keyed to the complete registered
    /// segment. None until initialization, or after failure/retirement. Worker
    /// setup only; caller must join this source/policy with captured loudness.
    pub fn header_gain_facts(
        &self,
        segment: &worker::Segment,
    ) -> Result<Option<crate::eq_contract::HeaderGainFacts>> {
        let entry = self.entry(segment)?;
        validate_authority(&self.authority, segment)?;
        check_pinned(&entry.inspected.file, &entry.inspected.observation)?;
        let captured = entry
            .header_gain
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(facts) = &captured
            && (!facts.source.matches_source(&entry.inspected.observation)
                || Some(facts.policy) != self.runtime.header_gain_policy()
                || Some(facts) != entry.inspected.header_gain.as_ref())
        {
            return Err(stale());
        }
        validate_authority(&self.authority, segment)?;
        Ok(captured)
    }
    /// The future application owner calls only after consumed end/stop ACK and actual joins.
    /// Refuse while a decoder source or read-only output lease still owns this entry.
    pub fn unregister(&mut self, identity: pcm::Identity) -> Result<()> {
        let slot = self
            .entries
            .iter()
            .position(|e| e.as_ref().is_some_and(|e| e.segment.identity == identity))
            .ok_or_else(stale)?;
        let e = self.entries[slot].as_ref().unwrap();
        if Arc::strong_count(&e.inspected.file) != 1 || Arc::strong_count(&e.diagnostic) != 1 {
            return Err(failure(
                transport::SourceFault::ResourceLimit,
                Cause::Limit,
                "Provider binding remains owned",
            ));
        }
        self.entries[slot] = None;
        Ok(())
    }
}
struct Pin<A: Authority> {
    file: Arc<std::fs::File>,
    observation: IdentifiedSource,
    authority: Rc<RefCell<A>>,
    segment: worker::Segment,
}
impl<A: Authority> worker::Lease for Pin<A> {
    fn validate(&mut self) -> std::result::Result<(), transport::SourceFault> {
        validate_authority(&self.authority, &self.segment).map_err(|e| e.fault)?;
        check_pinned(&self.file, &self.observation).map_err(|e| e.fault)?;
        validate_authority(&self.authority, &self.segment).map_err(|e| e.fault)
    }
}
impl<A: Authority + 'static> worker::Provider for DecoderProvider<A> {
    fn validate(&mut self, s: &worker::Segment) -> std::result::Result<(), transport::SourceFault> {
        let e = self.entry(s).map_err(|e| e.fault)?;
        validate_authority(&self.authority, s).map_err(|e| e.fault)?;
        check_pinned(&e.inspected.file, &e.inspected.observation).map_err(|e| e.fault)?;
        validate_authority(&self.authority, s).map_err(|e| e.fault)
    }
    fn pin(
        &mut self,
        s: &worker::Segment,
    ) -> std::result::Result<Box<dyn worker::Lease>, transport::SourceFault> {
        self.validate(s)?;
        let e = self.entry(s).map_err(|e| e.fault)?;
        // Reserve the lease before cloning its nested owned values. Failed
        // preparation never publishes a lease or alters the active-source bit.
        let storage=lease_storage::Reservation::<A>::reserve(s).map_err(|e|e.fault)?;
        #[cfg(feature="native-owner-hooks")]
        let _copy_scope=ffmpeg::native_final::continuation::lease_copy_scope(s);
        let observation=source_resources::clone_observation(&e.inspected.observation).map_err(|e|e.fault)?;
        let segment=source_resources::clone_segment(s).map_err(|e|e.fault)?;
        Ok(storage.install(Pin{file:e.inspected.file.clone(),observation,authority:self.authority.clone(),segment}))
    }
    fn open(
        &mut self,
        s: &worker::Segment,
        cancel: transport::Cancellation,
    ) -> std::result::Result<Box<dyn worker::Source>, transport::SourceFault> {
        #[cfg(feature="native-owner-hooks")]
        if ffmpeg::native_final::publication::active(){return ffmpeg::native_final::publication::open(self,s,cancel).map_err(|e|e.fault);}
        #[cfg(feature="native-owner-hooks")]
        if ffmpeg::native_final::task::active(){return ffmpeg::native_final::task::open(self,s,cancel).map_err(|e|e.fault);}
        self.runtime.safe_admission().map_err(|e| e.fault)?;
        self.validate(s)?;
        if cancel.is_requested() {
            return Err(transport::SourceFault::Canceled);
        }
        // Preserve known-busy refusal before reserving new source memory.
        if self.active.load(Ordering::Acquire){return Err(transport::SourceFault::ResourceLimit);}
        let optional=self.entry(s).map_err(|e|e.fault)?.inspected.optional;
        if let Some(facts)=optional {
            self.runtime.require().map_err(|e|e.fault)?;
            #[cfg(feature="native-owner-hooks")]
            let mut continuation=if ffmpeg::native_final::continuation::active(){Some(ffmpeg::native_final::continuation::SourceOpening::begin(self,s,&cancel).map_err(|e|e.fault)?)}else{None};
            #[cfg(feature="native-owner-hooks")]
            let fail=ffmpeg::native_final::continuation::inner_null(s);
            #[cfg(not(feature="native-owner-hooks"))]
            let fail=false;
            let prepared=ffmpeg::source_owner::SourceReservation::<A>::reserve(s,fail).map_err(|e|e.fault)?;
            #[cfg(feature="native-owner-hooks")]
            let file=if let Some(ctx)=continuation.as_mut(){ctx.file(self,s).map_err(|e|e.fault)?}else{self.entry(s).map_err(|e|e.fault)?.inspected.file.clone()};
            #[cfg(not(feature="native-owner-hooks"))]
            let continuation=ffmpeg::lifecycle::SourceOpening::begin(self,s,&cancel).map_err(|e|e.fault)?;
            #[cfg(not(feature="native-owner-hooks"))]
            let file=continuation.file().map_err(|e|e.fault)?;
            let e=self.entry(s).map_err(|e|e.fault)?;
            self.active.compare_exchange(false,true,Ordering::AcqRel,Ordering::Acquire).map_err(|_|transport::SourceFault::ResourceLimit)?;
            let permit=Permit(self.active.clone());
            let observation=source_resources::clone_observation(&e.inspected.observation).map_err(|e|e.fault)?;
            let source=io::FileSource::new(file,observation,Some(cancel.clone())).map_err(|e|io_error(e).fault)?;
            validate_authority(&self.authority,s).map_err(|e|e.fault)?;
            if cancel.is_requested(){return Err(transport::SourceFault::Canceled);}
            let binding=ffmpeg::SourceBinding{runtime:self.runtime.clone(),segment:source_resources::clone_segment(s).map_err(|e|e.fault)?,facts,cancel,authority:self.authority.clone(),diagnostic:e.diagnostic.clone(),completion:e.completion.clone(),optional_completion:e.optional_completion.clone(),header_gain:e.header_gain.clone(),expected_header_gain:e.inspected.header_gain.clone(),expected_origin:e.inspected.opus_origin,expected_adts:e.inspected.adts_origin,
                format:match e.inspected.availability{Availability::OptionalFfmpeg(format)=>format,_=>return Err(transport::SourceFault::Internal)},permit};
            #[cfg(feature="native-owner-hooks")]
            let binding = {
                let mut binding = binding;
                ffmpeg::native_final::continuation::common_provider(s);
                ffmpeg::native_final::continuation::test_binding(&mut binding);
                binding
            };
            let boxed=prepared.open(source,binding,e.inspected.adts_pce).map_err(|e|e.fault)?;
            #[cfg(feature="native-owner-hooks")]
            if let Some(ctx)=continuation{return ctx.install(self,s,boxed).map_err(|e|e.fault);}
            #[cfg(not(feature="native-owner-hooks"))]
            return continuation.install(self,s,boxed).map_err(|e|e.fault);
            #[cfg(feature="native-owner-hooks")]
            return Ok(boxed);
        }
        let e = self.entry(s).map_err(|e| e.fault)?;
        self.active
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| transport::SourceFault::ResourceLimit)?;
        let permit = Permit(self.active.clone());
        let source = io::FileSource::new(
            e.inspected.file.clone(),
            source_resources::clone_observation(&e.inspected.observation).map_err(|e| e.fault)?,
            Some(cancel.clone()),
        )
        .map_err(|e| io_error(e).fault)?;
        validate_authority(&self.authority, s).map_err(|e| e.fault)?;
        if cancel.is_requested() {
            return Err(transport::SourceFault::Canceled);
        }
        Ok(symphonia::open_source(
            source,
            SourceGuard::new(
                source_resources::clone_segment(s).map_err(|e| e.fault)?,
                cancel,
                self.authority.clone(),
                e.diagnostic.clone(),
            ),
            e.inspected.probe.as_ref().unwrap().stream.clone(),
            e.inspected.probe.as_ref().unwrap().identity.clone(),
            e.completion.clone(),
            permit,
        ))
    }
}
impl<A: Authority> DecoderProvider<A>{
    #[cfg(feature="native-owner-hooks")]
    pub(crate) fn registered_entry_count(&self)->usize{self.entries.iter().flatten().count()}
    #[cfg(feature="native-owner-hooks")]
    pub(crate) fn contains_original_entry(&self,id:pcm::Identity)->bool{self.entries.iter().flatten().any(|e|e.segment.identity==id)}
    #[cfg(feature="native-owner-hooks")]
    pub(crate) fn original_final_exclusive(&mut self)->bool{
        if self.entries.iter().any(Option::is_some)||!self.runtime.safe_admission().is_ok(){return false;}
        let Some(active)=Arc::get_mut(&mut self.active)else{return false;};if *active.get_mut(){return false;}
        let Some(authority)=Rc::get_mut(&mut self.authority)else{return false;};
        authority.get_mut().final_lifetime_exclusive()
    }
}

struct Permit(Arc<AtomicBool>);
impl<A: Authority + 'static> DecoderProvider<A> {
    #[cfg(any(test, feature="ordinary-owner-verification", feature="native-owner-hooks"))]
    pub(crate) fn persistent_backing_witness(
        &self,
    ) -> crate::playback::session::source::backing::Result<
        crate::playback::session::source::backing::ProviderBackingWitness,
    > {
        crate::playback::session::source::backing::ProviderBackingWitness::from_original(
            &self.authority,
            &self.active,
        )
    }
}
#[cfg(all(test, windows))]
mod persistent_backing_controls {
    #[test]
    fn actual_source_provider_persistent_backing_lifetime() {
        crate::playback::session::source::backing::controls::control_actual_private_provider_lifetime(
            |provider| provider.persistent_backing_witness(),
        );
    }
}
impl Drop for Permit {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

#[cfg(feature="external-lifecycle-verification")]
pub use ffmpeg::external_lifecycle::run as external_lifecycle_diagnostic;
