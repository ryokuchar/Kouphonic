//! Typed application facade. The app-wide Engine owns the provider thread;
//! each port reports actual source retirement and original output-thread join.
#[cfg(test)]
pub(crate) use super::test_hooks::Gate as DeviceTestGate;
use super::{
    app_engine,
    decoder::{DecoderFormat, DecoderIo, SeekPreparation},
    session as s,
};
#[path = "eq_events.rs"]
mod eq_events;
pub use crate::platform::audio::{
    EndpointPolicy, NativeError, NativeFormat, OpenRequest, OutputMode,
};
use eq_events::EqMailbox;
#[cfg(test)]
#[path = "../../dev/tests/atomic_target_admission.rs"]
mod atomic_target_tests;
#[cfg(test)]
#[path = "../../dev/tests/completed_tuple_boundary.rs"]
mod completed_tuple_boundary_controls;
#[cfg(test)]
#[path = "../../dev/tests/eq_lifecycle_application.rs"]
mod eq_hook_tests;
#[cfg(test)]
#[path = "../../dev/tests/initial_processing_forwarding.rs"]
mod initial_processing_forwarding_controls;
pub(crate) use eq_events::{
    EqEventKey, EqLifecycleError, EqOutputRetired, EqPlaybackEvent, EqPlaybackEventKind,
    EqReadyRole,
};
#[derive(Clone, Debug)]
pub struct OutputInfo {
    pub requested_mode: OutputMode,
    pub actual_mode: OutputMode,
    pub endpoint_id: String,
    pub endpoint_policy: EndpointPolicy,
    pub format: super::conversion::AudioFormat,
    pub buffer_frames: u32,
    pub period_frames: usize,
}
use crate::{pcm, settings::audio::AudioSettings, worker::LibrarySource};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum DeviceState {
    Stopped,
    Opening,
    Playing,
    Paused,
    StoppingIO,
    Draining,
    Ended,
    DeviceLost,
    Error,
    Closing,
    Closed,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceFailure {
    Native(NativeError),
    Source(super::PlaybackFailure),
    Conversion,
    Transport,
    InitialDspRejected(crate::eq_contract::DspReason),
    WorkerPanicked,
}
/// Completed failure identity is independent of the latest control receipt.
/// Explicit replacement may own presentation while the old cause is reported.
#[derive(Clone, Debug)]
pub struct TerminalFailure {
    pub generation: u64,
    pub failure: DeviceFailure,
    pub detail: Option<Arc<str>>,
    /// Exact original completion evidence for presentation classification only.
    /// It neither clears the raw failure nor authorizes a successor admission.
    pub completed_tuple_change: Option<CompletedTupleChange>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CompletedTupleChange {
    pub boundary: TerminalBoundaryReceipt,
    pub cursor: super::typed_transport::Cursor,
    pub submissions: super::typed_transport::Submissions,
    pub output_released: bool,
}
impl CompletedTupleChange {
    fn from_original_report(
        generation: u64,
        boundary: TerminalBoundaryReceipt,
        report: &s::serial::Retirement,
        joined: bool,
        notification_error: Option<super::typed_transport::Error>,
        cancellation_notification_error: Option<super::typed_transport::Error>,
    ) -> Option<Self> {
        use super::typed_transport::Error;
        let identity = report.cursor.identity?;
        let retired = boundary.retirement;
        (matches!(
            report.decoder.as_ref(),
            Some(s::Fault::Transport(Error::IncompatibleTuple))
        ) && boundary.interruption == Some(Error::IncompatibleTuple)
            && boundary.identity == identity
            && identity.output_epoch == generation
            && identity.source_generation == retired.source_session
            && retired.retired_generation == generation
            && retired.consumed_identity == Some(identity)
            && retired.consumed_frame == Some(report.cursor.source_frame)
            && retired.reusable
            && retired.io_completed
            && retired.output_stop_acknowledged
            && retired.output_owner_joined
            && retired.notification_error.is_none()
            && report.cursor.ended
            && report.cursor.physical_frame != 0
            && report.cursor.output_frame != 0
            && report.cursor.source_frame != 0
            && report.submissions.content != 0
            && report.submissions.starvation == 0
            && report.output.is_none()
            && report.source_cleanup.is_none()
            && report.output_ack
            && report.source_retired
            && report.output_released
            && report.reusable()
            && joined
            && notification_error.is_none()
            && cancellation_notification_error.is_none())
        .then_some(Self {
            boundary,
            cursor: report.cursor,
            submissions: report.submissions,
            output_released: report.output_released,
        })
    }
}
/// One failed stream teardown, retained independently of later command identity.
/// Clock observation failure alone does not imply failed output release.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeviceTeardownFailure {
    pub stream_generation: u64,
    pub halt_error: Option<NativeError>,
    pub clock_error: Option<DeviceFailure>,
    pub close_error: Option<NativeError>,
}
impl DeviceTeardownFailure {
    pub fn release_failed(self) -> bool {
        self.halt_error.is_some() || self.close_error.is_some()
    }
}
/// Exclusive conversion requires an explicit caller choice of the target format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExclusiveConversion {
    ExactSourceRateAndChannels,
    SelectedFormat,
}
#[derive(Debug)]
pub enum DeviceControlError {
    Native(NativeError),
    Thread(std::io::Error),
    InvalidSource,
    SeekUnavailable,
    NoSource,
    Closed,
    SuccessorQueue(s::Fault),
    Exhausted,
    InvalidGain,
    StaleOutputIntent,
    StaleDspIntent,
    WorkerPanicked,
    Teardown(DeviceTeardownFailure),
    Retirement(Box<s::serial::Retirement>),
}
impl std::fmt::Display for DeviceControlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Device playback control failed: {self:?}")
    }
}
impl std::error::Error for DeviceControlError {}
/// Latest accepted Next/Finish, retained independently of playback/cleanup faults.
/// None source/ticket identifies Finish. Admission does not imply consumption.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SuccessorReceipt {
    pub output_generation: u64,
    pub source_session: Option<u64>,
    pub ticket: Option<u64>,
    pub notification_error: Option<super::typed_transport::Error>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CandidateDiscardTicket {
    generation: u64,
    source: u64,
}
impl CandidateDiscardTicket {
    pub fn generation(self) -> u64 {
        self.generation
    }
    pub fn source_session(self) -> u64 {
        self.source
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CandidateDiscardAdmission {
    pub ticket: CandidateDiscardTicket,
    pub notification_error: Option<super::typed_transport::Error>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CandidateDiscardStatus {
    /// Exact original queued input was dropped before provider acquisition.
    /// No B native decoder, Ready identity or PCM/render owner ever existed.
    CanceledBeforeOpen {
        processing_acknowledged: bool,
    },
    Pending {
        native_io_retired: bool,
        render_returned: bool,
        processing_acknowledged: bool,
    },
    /// Opened B: actual binding release after all original owner fences.
    /// Unopened B: the original input drop and explicit processing-owner ACK.
    /// Neither route manufactures a consumed/source-retired identity.
    Completed,
    /// Whole-task retirement can supersede selective cleanup. Its actual proof
    /// stays distinct; it never manufactures a successful selective receipt.
    TaskRetired(TargetRetirement),
    Stale,
}
pub use s::DesiredState;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransitionReason {
    FreshStart,
    /// Fresh processing/output admission over the exact retained same source.
    Resume,
    /// Restart the same source at its consumed position with explicit Saved EQ.
    ApplyEqualizer,
    ManualSkip,
    QueueRestore,
    AutomaticSuccessor,
    LaunchRestore,
}
/// Source-independent captures only. Destination loudness/header/peak facts are
/// acquired once by the existing source owner, never copied from the old track.
#[derive(Clone, Copy)]
pub struct ProcessingCapture {
    pub settings: AudioSettings,
    pub output: Option<crate::eq_contract::OutputSetupIntent>,
    pub dsp: Option<crate::eq_contract::ProcessingIntent>,
    pub requires_initial_float: bool,
}
impl ProcessingCapture {
    fn initial_setup(self) -> Result<Option<s::InitialProcessingSetup>, DeviceControlError> {
        match (self.dsp, self.requires_initial_float) {
            (None, false) => Ok(None),
            (None, true) => Err(DeviceControlError::StaleDspIntent),
            (Some(intent), requires_initial_float) => {
                s::InitialProcessingSetup::new(intent, requires_initial_float)
                    .map(Some)
                    .map_err(|_| DeviceControlError::StaleDspIntent)
            }
        }
    }
}
#[derive(Clone, Copy)]
pub enum TargetProcessing {
    /// Current Saved capture for explicit fresh starts and launch re-admission.
    Fresh(ProcessingCapture),
    /// Application's admitted intent, including deferred Saved edits. No PCM,
    /// Applied receipt, source facts or old processing bank may be persisted.
    Retained(ProcessingCapture),
}
#[derive(Clone, Copy)]
pub struct TargetRequest {
    pub operation: u64,
    pub frame: u64,
    pub desired: DesiredState,
    pub membership_revision: u64,
    pub query_revision: u64,
    pub reason: TransitionReason,
    pub processing: TargetProcessing,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TargetStamp {
    pub operation: u64,
    pub generation: u64,
    pub source_session: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetStatus {
    Pending,
    Ready {
        frame: u64,
        desired: DesiredState,
    },
    /// Actual EOF is nonplaying, even if the admitted intent was Playing.
    Ended {
        frame: u64,
    },
    Failed(DeviceFailure),
    Superseded,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetirementStamp {
    pub operation: u64,
    pub generation: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlOriginKind {
    /// Accepted positional intent; a later admission must validate this frame.
    RequestedPosition,
    /// Explicit Stop origin. Historical consumed audio remains separate.
    Stop,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ControlOrigin {
    pub generation: u64,
    pub source_session: u64,
    pub frame: u64,
    pub kind: ControlOriginKind,
}
/// Returned only after original task completion. Each fence is independently
/// reported. Reuse also accounts for a job rejected before owner acquisition;
/// absence of such an owner never fabricates a successful original join.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TargetRetirement {
    pub stamp: RetirementStamp,
    pub retired_generation: u64,
    pub source_session: u64,
    pub consumed_identity: Option<pcm::Identity>,
    pub consumed_frame: Option<u64>,
    /// Validated current-source origin when no audio was consumed. Prefer the
    /// actual consumed_frame when present; this is never physical consumption.
    pub validated_frame: Option<u64>,
    /// Current control position, distinct from the retired task's historical
    /// consumption and validation. RequestedPosition is never a seek success.
    pub control_origin: Option<ControlOrigin>,
    pub output_stop_acknowledged: bool,
    pub io_completed: bool,
    pub output_owner_joined: bool,
    pub reusable: bool,
    pub notification_error: Option<super::typed_transport::Error>,
}
/// Exact renderer terminal policy plus actual original cleanup. Observation is
/// not an automatic-start permit; Queue still validates the original action,
/// selected membership and source, and consumes a generation at most once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalBoundaryReceipt {
    pub policy: super::typed_transport::boundary::PolicyWord,
    pub identity: pcm::Identity,
    pub retirement: TargetRetirement,
    /// Actual bounded readiness/tuple interruption, retained as a diagnostic.
    /// Never a source/native/write fault or a fabricated clean Ended result.
    pub interruption: Option<super::typed_transport::Error>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreparationPhase {
    Opening,
    Preparing,
    Positioning,
    Buffering,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DevicePreparation {
    pub generation: u64,
    pub device_generation: u64,
    pub source_session: u64,
    pub target_frame: u64,
    pub phase: PreparationPhase,
    pub prefix: Option<SeekPreparation>,
    pub io: DecoderIo,
}
#[derive(Clone, Debug)]
pub struct DeviceSnapshot {
    pub generation: u64,
    /// Admission identity, retained across Pause/Resume/Stop/replay, never paths.
    pub source_session: u64,
    /// Verified source frames; None is unknown, Some(0) is actual zero.
    pub duration_frames: Option<u64>,
    pub source_sample_rate: u32,
    pub device_generation: u64,
    pub state: DeviceState,
    /// Effective control origin retained for compatibility; not consumed audio.
    pub position_frames: u64,
    pub played_position_frames: u64,
    pub requested_position_frames: Option<u64>,
    pub preparation: Option<DevicePreparation>,
    pub seek_available: bool,
    pub clock_available: bool,
    pub output_stop_acknowledged: bool,
    pub worker_completed: bool,
    pub failure: Option<DeviceFailure>,
    pub teardown_failure: Option<DeviceTeardownFailure>,
    /// Immutable negotiation data shared by owner/application/frontend reads.
    /// This carries no driver/COM ownership; retained snapshots cannot delay close.
    pub output: Option<Arc<OutputInfo>>,
    /// Accepted output-frame submissions for the latest output owner, retained
    /// through retirement and reset only when a new output task is admitted.
    /// Silence = starvation + verified terminal padding; zero-gain PCM is content.
    /// These counters never advance the device-consumed source cursor.
    pub silent_frames: u64,
    pub starvation_frames: u64,
    pub padding_frames: u64,
    pub submitted_content_frames: u64,
}

#[derive(Clone)]
struct Selection {
    seek_supported:Option<bool>,
    track: u64,
    observation: crate::import_source::IdentifiedSource,
    facts: crate::metadata::technical::Facts,
    session: u64,
    membership: u64,
    query: u64,
}
impl Selection{
 fn can_seek(&self)->bool{self.seek_supported.unwrap_or(self.facts.stream.backend==crate::metadata::technical::Backend::Symphonia)}
}

enum Target {
    Exact(u64),
    Consumed,
}
struct Pending {
    generation: u64,
    target: Target,
    settings: AudioSettings,
}
struct Live {
    generation: u64,
    port: s::serial::Port,
    ready: Option<s::Ready>,
    settings: AudioSettings,
    selection: Selection,
    description: Option<Arc<str>>,
    successor: Option<Selection>,
    // Immutable ticket of the actually accepted B input, including pre-Ready.
    successor_ticket: Option<u64>,
    successor_ready: Option<s::Ready>,
    decision_sent: bool,
    logical_exhaustion: Option<super::typed_transport::boundary::PolicyWord>,
    discard: Option<CandidateDiscardAdmission>,
    restart_after_drain: bool,
    output_session: u64,
    start_frame: u64,
    next_ticket: u64,
    notification_error: Option<super::typed_transport::Error>,
    cancellation_notification_error: Option<super::typed_transport::Error>,
}
const TRIM_UNKNOWN: &str = " · Trim unknown: intended gapless boundary unverified";
fn source_description(selection: &Selection, ready: &s::Ready) -> Arc<str> {
    stream_description(
        &selection.facts.stream,
        &ready.decision,
        ready.boundary_trim_unknown,
    )
    .into()
}
// Presentation only: facts were validated by the existing source owner. Raw
// decoder trim counts and live integer bypass cannot be inferred from this tuple.
fn stream_description(
    stream: &crate::metadata::technical::Stream,
    decision: &super::output_policy::Decision,
    boundary_trim_unknown: bool,
) -> String {
    use crate::metadata::technical::{Backend, Codec, Container, Native, Trim};
    use pcm::{MappingTier, Speaker};
    let backend = match stream.backend {
        Backend::Symphonia => "Symphonia",
        Backend::OptionalFfmpeg => "FFmpeg (optional)",
    };
    let container = match stream.container {
        Container::Flac => "FLAC",
        Container::Wave => "WAV",
        Container::Rf64 => "RF64",
        Container::Aiff => "AIFF/AIFC",
        Container::Mp3 => "MPEG audio",
        Container::Vorbis => "Ogg",
        Container::Adts => "ADTS",
        Container::Mp4 => "MP4",
        Container::Opus => "Ogg",
        Container::WavPack => "WavPack",
    };
    let codec = match stream.codec {
        Codec::Flac => "FLAC",
        Codec::Pcm => "PCM",
        Codec::Mp3 => "MP3",
        Codec::Vorbis => "Vorbis",
        Codec::AacLc => "AAC-LC",
        Codec::Alac => "ALAC",
        Codec::Opus => "Opus",
        Codec::WavPack => "WavPack",
    };
    let native = match stream.native {
        Native::Integer {
            signed,
            container_bits,
            valid_bits,
        } => format!(
            "{} PCM, {} valid bits / {}-bit container",
            if signed { "Signed" } else { "Unsigned" },
            valid_bits,
            container_bits
        ),
        Native::F32 => "F32".into(),
        Native::F64 => "F64".into(),
    };
    let trim = match stream.trim {
        Trim::Unavailable => "Trim unavailable".into(),
        Trim::None => "No encoder delay/padding".into(),
        Trim::DecoderOwned { leading, trailing } => {
            format!("Decoder-owned trim: {leading} leading / {trailing} trailing frames")
        }
        Trim::VorbisGranules => "Vorbis granule trim".into(),
        Trim::BackendOwned => "Backend-owned trim (raw counts unavailable)".into(),
    };
    let source = decision.source;
    let output = decision.wire.tuple();
    let mapping = match decision.mapping {
        MappingTier::Exact => "Speaker identity preserved",
        MappingTier::ZeroInsertion
            if source.layout.channels() == 1 && !output.layout().contains(source.layout) =>
        {
            "Mono duplicated at unity to FL/FR"
        }
        MappingTier::ZeroInsertion => "Lossless speaker placement",
        MappingTier::StereoFold | MappingTier::StereoFoldInserted => "Downmixed to stereo",
        MappingTier::MonoFold => "Downmixed to mono",
    };
    let silent = output
        .layout()
        .speakers()
        .iter()
        .enumerate()
        .filter(|(index, _)| decision.active_channels & (1 << index) == 0)
        .map(|(_, speaker)| speaker_label(*speaker))
        .collect::<Vec<_>>()
        .join("/");
    let silent = if silent.is_empty() {
        String::new()
    } else {
        format!(" · Extra channels silent (zero insertion): {silent}")
    };
    let folds = matches!(
        decision.mapping,
        MappingTier::StereoFold | MappingTier::StereoFoldInserted | MappingTier::MonoFold
    );
    let lfe = if folds {
        if decision.requested.include_lfe == pcm::IncludeLfe::On {
            "LFE downmix policy: On"
        } else {
            "LFE downmix policy: Off"
        }
    } else if source.layout.index(Speaker::Lfe).is_some() {
        "Native LFE preserved; downmix policy inactive"
    } else {
        "LFE downmix policy inactive"
    };
    let rate = if decision.resample {
        format!("Resampled: {} Hz → {} Hz", source.rate, output.rate())
    } else {
        format!("Source rate retained: {} Hz", source.rate)
    };
    format!(
        "{backend} · {container}/{codec} · Container stream index {} (zero-based), backend stream ID {} · {} container streams\nNative: {native} · Source: {} Hz, {} · {trim}\nProcessing precision policy: {:?} · Output: {} Hz, {}, {} ({} valid bits / {}-bit container) · {mapping}{silent} · {lfe} · {rate}{}",
        stream.stream_index,
        stream.stream_id,
        stream.stream_count,
        source.rate,
        layout_description(source.layout),
        decision.processing_precision,
        output.rate(),
        layout_description(output.layout()),
        match output.encoding() {
            pcm::Encoding::Pcm16 | pcm::Encoding::Pcm24In32 | pcm::Encoding::Pcm32 => "Signed PCM",
            pcm::Encoding::Pcm24 => "Packed signed PCM",
            pcm::Encoding::Float32 | pcm::Encoding::Float64 => "IEEE float",
        },
        output.valid_bits(),
        output.container_bits(),
        if boundary_trim_unknown {
            TRIM_UNKNOWN
        } else {
            ""
        },
    )
}
fn speaker_label(speaker: pcm::Speaker) -> &'static str {
    use pcm::Speaker::*;
    match speaker {
        Fl => "FL",
        Fr => "FR",
        Fc => "FC",
        Lfe => "LFE",
        Bl => "BL",
        Br => "BR",
        Bc => "BC",
        Sl => "SL",
        Sr => "SR",
        Flc => "FLC",
        Frc => "FRC",
        Tc => "TC",
        Tfl => "TFL",
        Tfc => "TFC",
        Tfr => "TFR",
        Tbl => "TBL",
        Tbc => "TBC",
        Tbr => "TBR",
    }
}
fn layout_description(layout: pcm::Layout) -> String {
    let speakers = layout
        .speakers()
        .iter()
        .map(|speaker| speaker_label(*speaker))
        .collect::<Vec<_>>()
        .join("/");
    format!(
        "{} ch [{}], mask 0x{:X}",
        layout.channels(),
        speakers,
        layout.mask()
    )
}

#[cfg(test)]
mod description_tests {
    use super::*;
    use crate::{metadata::technical as facts, playback::output_policy as policy};
    fn stream() -> facts::Stream {
        facts::Stream {
            backend: facts::Backend::Symphonia,
            container: facts::Container::Vorbis,
            codec: facts::Codec::Vorbis,
            profile: 0,
            stream_id: 123456789,
            stream_index: 0,
            stream_count: 1,
            default_audio_count: 1,
            sample_rate: 44100,
            channel_mask: 3,
            native: facts::Native::F32,
            total_kind: facts::TotalKind::Unknown,
            total_frames: None,
            trim: facts::Trim::Unavailable,
            timebase_num: 1,
            timebase_den: 44100,
            capability_revision: 1,
            spec_revision: 1,
        }
    }
    fn decision(
        source: pcm::Layout,
        target: pcm::Layout,
        rate: u32,
        lfe: pcm::IncludeLfe,
    ) -> policy::Decision {
        policy::shared_decision(
            policy::EndpointKey {
                id: "synthetic".into(),
                generation: 1,
            },
            policy::Source {
                rate: 44100,
                layout: source,
                native: pcm::NativeSample::F32,
            },
            policy::Preferences {
                include_lfe: lfe,
                ..Default::default()
            },
            policy::Tuple::new(
                rate,
                target.mask(),
                pcm::Encoding::Float32,
                policy::HeaderForm::Extensible,
            )
            .unwrap()
            .wire(),
        )
        .unwrap()
    }
    #[test]
    fn audio_description_stream_identity_trim_and_precision_policy_are_independent() {
        let mut stream = stream();
        let layout = pcm::Conventional::Stereo.layout();
        let mut d = decision(layout, layout, 44100, pcm::IncludeLfe::Off);
        for (trim, expected) in [
            (facts::Trim::Unavailable, "Trim unavailable"),
            (facts::Trim::None, "No encoder delay/padding"),
            (
                facts::Trim::DecoderOwned {
                    leading: 17,
                    trailing: 23,
                },
                "Decoder-owned trim: 17 leading / 23 trailing frames",
            ),
            (facts::Trim::VorbisGranules, "Vorbis granule trim"),
            (
                facts::Trim::BackendOwned,
                "Backend-owned trim (raw counts unavailable)",
            ),
        ] {
            stream.trim = trim;
            let text = stream_description(&stream, &d, false);
            assert!(text.contains(expected), "{text}");
            assert!(
                text.contains("Container stream index 0 (zero-based), backend stream ID 123456789")
            );
            assert!(!text.contains(TRIM_UNKNOWN));
            assert!(stream_description(&stream, &d, true).contains(TRIM_UNKNOWN));
        }
        stream.backend = facts::Backend::OptionalFfmpeg;
        stream.container = facts::Container::Mp4;
        stream.codec = facts::Codec::Alac;
        stream.stream_index = 2;
        stream.stream_id = 2;
        stream.stream_count = 4;
        stream.native = facts::Native::Integer {
            signed: true,
            container_bits: 32,
            valid_bits: 24,
        };
        d.source.native = pcm::NativeSample::Integer(
            pcm::IntegerSpec::new(32, 24, true, pcm::Alignment::Left).unwrap(),
        );
        d.wire = policy::Tuple::new(
            44100,
            3,
            pcm::Encoding::Pcm24In32,
            policy::HeaderForm::Extensible,
        )
        .unwrap()
        .wire();
        let integer = stream_description(&stream, &d, false);
        assert!(integer.contains("Processing precision policy: F32"));
        assert!(!integer.contains("F32 processing") && !integer.contains("bypass"));
        // ForceF64 still reports a policy, never live integer-bypass telemetry.
        d.requested.precision = pcm::PrecisionPolicy::ForceF64;
        d.processing_precision = pcm::Precision::F64;
        let text = stream_description(&stream, &d, false);
        assert!(text.contains("FFmpeg (optional) · MP4/ALAC"));
        assert!(text.contains("index 2 (zero-based), backend stream ID 2 · 4 container streams"));
        assert!(text.contains("24 valid bits / 32-bit container"));
        assert!(text.contains("Processing precision policy: F64"));
        assert!(
            !text.contains("F64 processing")
                && !text.contains("bit-perfect")
                && !text.contains("bypass")
        );
        stream.stream_index = 3;
        assert_ne!(text, stream_description(&stream, &d, false));
    }
    #[test]
    fn audio_description_mapping_layout_rate_and_output_index_silence() {
        use pcm::{Conventional::*, IncludeLfe::*, Speaker::*};
        let stream = stream();
        for (source, target, expected, silence) in [
            (Stereo, Stereo, "Speaker identity preserved", ""),
            (
                Stereo,
                FiveOneSide,
                "Lossless speaker placement",
                "FC/LFE/SL/SR",
            ),
            (Mono, Stereo, "Mono duplicated at unity to FL/FR", ""),
            (FiveOneSide, Stereo, "Downmixed to stereo", ""),
            (FiveOneSide, Mono, "Downmixed to mono", ""),
            (
                FiveOneSide,
                FiveOneBack,
                "Downmixed to stereo",
                "FC/LFE/BL/BR",
            ),
        ] {
            for lfe in [Off, On] {
                let d = decision(source.layout(), target.layout(), 48000, lfe);
                let text = stream_description(&stream, &d, false);
                assert!(text.contains(expected), "{text}");
                assert!(text.contains("Source: 44100 Hz") && text.contains("Output: 48000 Hz"));
                assert!(text.contains("Resampled: 44100 Hz → 48000 Hz"));
                assert!(text.contains(&format!("mask 0x{:X}", source.mask())));
                assert!(text.contains(&format!("mask 0x{:X}", target.mask())));
                if silence.is_empty() {
                    assert!(!text.contains("Extra channels silent"));
                } else {
                    assert!(
                        text.contains(&format!(
                            "Extra channels silent (zero insertion): {silence}"
                        )),
                        "{text}"
                    );
                }
                if text.contains("Downmixed") {
                    assert!(text.contains(if lfe == On {
                        "LFE downmix policy: On"
                    } else {
                        "LFE downmix policy: Off"
                    }));
                }
            }
        }
        let permuted = pcm::Layout::new(&[Fr, Fl]).unwrap();
        let text = stream_description(
            &stream,
            &decision(permuted, Stereo.layout(), 44100, Off),
            false,
        );
        assert!(text.contains("Speaker identity preserved") && text.contains("[FR/FL]"));
        assert!(text.contains("Source rate retained: 44100 Hz"));
        let text = stream_description(
            &stream,
            &decision(FiveOneSide.layout(), FiveOneSide.layout(), 44100, Off),
            false,
        );
        assert!(text.contains("Native LFE preserved; downmix policy inactive"));
    }
    #[test]
    fn audio_description_reports_actual_wire_independently_of_source_precision() {
        let layout = pcm::Conventional::Stereo.layout();
        for native in [
            facts::Native::F32,
            facts::Native::F64,
            facts::Native::Integer {
                signed: true,
                container_bits: 32,
                valid_bits: 24,
            },
        ] {
            let mut stream = stream();
            stream.native = native;
            for (encoding, expected) in [
                (
                    pcm::Encoding::Pcm16,
                    "Signed PCM (16 valid bits / 16-bit container)",
                ),
                (
                    pcm::Encoding::Pcm24,
                    "Packed signed PCM (24 valid bits / 24-bit container)",
                ),
                (
                    pcm::Encoding::Pcm24In32,
                    "Signed PCM (24 valid bits / 32-bit container)",
                ),
                (
                    pcm::Encoding::Pcm32,
                    "Signed PCM (32 valid bits / 32-bit container)",
                ),
                (
                    pcm::Encoding::Float32,
                    "IEEE float (32 valid bits / 32-bit container)",
                ),
                (
                    pcm::Encoding::Float64,
                    "IEEE float (64 valid bits / 64-bit container)",
                ),
            ] {
                let base = decision(layout, layout, 48000, pcm::IncludeLfe::Off);
                let source_native = match native {
                    facts::Native::F32 => pcm::NativeSample::F32,
                    facts::Native::F64 => pcm::NativeSample::F64,
                    facts::Native::Integer { .. } => pcm::NativeSample::Integer(
                        pcm::IntegerSpec::new(32, 24, true, pcm::Alignment::Left).unwrap(),
                    ),
                };
                let d = policy::shared_decision(
                    base.endpoint.clone(),
                    policy::Source {
                        native: source_native,
                        ..base.source
                    },
                    base.requested,
                    policy::Tuple::new(48000, 3, encoding, policy::HeaderForm::Extensible)
                        .unwrap()
                        .wire(),
                )
                .unwrap();
                let text = stream_description(&stream, &d, false);
                let output = text.split(" · Output: ").nth(1).unwrap();
                assert!(output.starts_with("48000 Hz, 2 ch [FL/FR], mask 0x3, "));
                assert!(output.contains(expected), "{text}");
                assert!(!text.contains("bit-perfect"));
                // Only bounded ASCII wire facts are added to the existing plan.
                // Two bit widths have at most two digits; no source text/path.
                assert!(format!(", {expected}").len() <= 54);
            }
        }
    }
}
impl Live {
    fn exhaustion_obsolete(&self) -> bool {
        let boundary = self.port.boundary_handle();
        boundary.enabled()
            && matches!(
                boundary.gate.snapshot().state(),
                super::typed_transport::boundary::State::Ineligible
                    | super::typed_transport::boundary::State::Eligible
            )
            && self.logical_exhaustion.is_some_and(|old| {
                boundary
                    .policy()
                    .is_some_and(|p| p.load().mode() != old.mode())
            })
    }
    fn poll_ready(
        &mut self,
        snapshot: &mut DeviceSnapshot,
        endpoint: &EndpointPolicy,
        selected:&mut Option<Selection>,
        hooks: &mut EqMailbox,
    ) -> Result<(), EqLifecycleError> {
        for _ in 0..2 {
            let Some(mut ready) = self.port.take_ready() else {
                break;
            };
            if self
                .discard
                .is_some_and(|d| d.ticket.source == ready.identity.source_generation)
            {
                // Off-render original metadata disposition, not B admission.
                continue;
            }
            hooks.ready(
                &ready,
                if ready.identity.source_generation == self.selection.session {
                    EqReadyRole::Current
                } else {
                    EqReadyRole::Successor
                },
            )?;
            if let Some(facts)=&ready.dsp_facts {
                let capability=Some(facts.seek_supported);
                if ready.identity.source_generation==self.selection.session{self.selection.seek_supported=capability;}
                else if let Some(next)=self.successor.as_mut().filter(|s|s.session==ready.identity.source_generation){next.seek_supported=capability;}
                if let Some(current)=selected.as_mut().filter(|s|s.session==ready.identity.source_generation){current.seek_supported=capability;snapshot.seek_available=current.can_seek();}
            }
            // Only the bounded control event owns the shared raw fact. Ordinary
            // presentation must not pin retired A and block the next C capture.
            ready.dsp_facts = None;
            if ready.identity.source_generation != self.selection.session {
                self.successor_ready = Some(ready);
                continue;
            }
            let tuple = ready.decision.wire.tuple();
            let float = matches!(
                tuple.encoding(),
                pcm::Encoding::Float32 | pcm::Encoding::Float64
            );
            let (bits, valid) = match tuple.encoding() {
                pcm::Encoding::Float32 | pcm::Encoding::Pcm32 => (32, 32),
                pcm::Encoding::Float64 => (64, 64),
                pcm::Encoding::Pcm16 => (16, 16),
                pcm::Encoding::Pcm24 => (24, 24),
                pcm::Encoding::Pcm24In32 => (32, 24),
            };
            let mode = if ready.decision.mode == super::output_policy::Mode::Shared {
                OutputMode::Shared
            } else {
                OutputMode::Exclusive
            };
            snapshot.output = Some(Arc::new(OutputInfo {
                requested_mode: mode,
                actual_mode: mode,
                endpoint_id: ready.decision.endpoint.id.clone(),
                endpoint_policy: endpoint.clone(),
                format: super::conversion::AudioFormat {
                    sample_rate: tuple.rate(),
                    channels: tuple.layout().channels() as u16,
                    channel_mask: u64::from(tuple.layout().mask()),
                    container_bits: bits,
                    valid_bits: valid,
                    encoding: if float {
                        super::conversion::SampleEncoding::Float
                    } else {
                        super::conversion::SampleEncoding::SignedInteger
                    },
                },
                buffer_frames: ready.buffer_frames as u32,
                period_frames: ready.period_frames,
            }));
            snapshot.device_generation = ready.identity.device_generation;
            self.description = Some(source_description(&self.selection, &ready));
            self.ready = Some(ready);
        }
        Ok(())
    }
    fn observe_cursor(
        &mut self,
        cursor: super::typed_transport::Cursor,
        snapshot: &mut DeviceSnapshot,
        selected: &mut Option<Selection>,
        description: &mut Arc<str>,
    ) -> Option<(Option<pcm::Identity>, pcm::Identity)> {
        let mut promoted = None;
        if self
            .successor_ready
            .as_ref()
            .is_some_and(|r| Some(r.identity) == cursor.identity)
            && let Some(selection) = self.successor.take()
        {
            let previous = self.selection.session;
            self.successor_ticket = None;
            // The consumed candidate becomes the live owner. Only a matching
            // display projection needs its own independent source buffers.
            self.selection = selection;
            self.start_frame = 0;
            let predecessor = self.ready.as_ref().map(|r| r.identity);
            self.ready = self.successor_ready.take();
            promoted = self.ready.as_ref().map(|r| (predecessor, r.identity));
            self.logical_exhaustion = None;
            let boundary = self.port.boundary_handle();
            self.decision_sent = if boundary.enabled() {
                // Only matching consumed B promotes this task's next logical
                // boundary. Ready/prime alone cannot reopen its committed gate;
                // an explicit cancellation or physical drain remains sticky.
                let committed = boundary.gate.snapshot();
                match committed.authorization().checked_add(1) {
                    Some(next) if next <= super::typed_transport::boundary::MAX_AUTHORIZATION => {
                        boundary.gate.advance_boundary(committed, next).is_err()
                    }
                    _ => {
                        boundary.gate.cancel();
                        true
                    }
                }
            } else {
                false
            };
            self.description = self
                .ready
                .as_ref()
                .map(|ready| source_description(&self.selection, ready));
            // A separately selected explicit replacement must not be overwritten
            // by final consumption from the retiring output.
            if snapshot.source_session == previous {
                *selected = Some(self.selection.clone());
                snapshot.source_session = self.selection.session;
                snapshot.duration_frames = self.selection.facts.stream.total_frames;
                snapshot.source_sample_rate = self.selection.facts.stream.sample_rate;
                snapshot.seek_available=self.selection.can_seek();
                if let Some(value) = &self.description {
                    *description = value.clone();
                }
            }
        }
        if cursor.identity.is_some()
            && snapshot.source_session == self.selection.session
            && self
                .ready
                .as_ref()
                .is_some_and(|r| Some(r.identity) == cursor.identity)
        {
            snapshot.position_frames = cursor.source_frame;
            // Empty initial EOF is validated position, not consumed content.
            // Apply this to telemetry too, before the final receipt can arrive.
            snapshot.clock_available = cursor.physical_frame != 0;
            if snapshot.clock_available {
                snapshot.played_position_frames = cursor.source_frame;
            } else if cursor.ended {
                snapshot.played_position_frames = 0;
            }
            if cursor.ended {
                snapshot.duration_frames = Some(cursor.source_frame);
            }
        }
        promoted
    }
}
type OutputFactory<O> = Box<dyn Fn(&EndpointPolicy, u64) -> s::Result<(O, s::Signals)> + Send>;
struct State<O: s::OutputFactory> {
    control_origin: Option<ControlOrigin>,
    target: Option<(TargetStamp, u64, DesiredState)>,
    retiring_target: Option<RetirementStamp>,
    target_retirement: Option<TargetRetirement>,
    last_task_retirement: Option<TargetRetirement>,
    terminal_boundary: Option<TerminalBoundaryReceipt>,
    #[cfg(test)]
    terminal_diagnostic: Option<String>,
    discard_issued: Option<CandidateDiscardTicket>,
    discard_completed: Option<CandidateDiscardTicket>,
    discard_acknowledged: Option<CandidateDiscardTicket>,
    engine: s::engine::Handle<O>,
    open: OutputFactory<O>,
    endpoint: EndpointPolicy,
    selected: Option<Selection>,
    live: Option<Live>,
    pending: Option<Pending>,
    settings: AudioSettings,
    paused: bool,
    closing: bool,
    fatal: bool,
    snapshot: DeviceSnapshot,
    applied: Option<(u64, u64)>,
    description: Arc<str>,
    gain: f64,
    output_setup: Option<crate::eq_contract::OutputSetupIntent>,
    initial_dsp_setup: Option<s::InitialProcessingSetup>,
    failed_retirement: Option<s::serial::Retirement>,
    paused_target: Option<u64>,
    reset_after_stop: bool,
    failure_detail: Option<Arc<str>>,
    terminal_failure: Option<TerminalFailure>,
    continuous: bool,
    require_boundary_registration: bool,
    interruption: Option<super::typed_transport::Error>,
    successor_receipt: Option<SuccessorReceipt>,
    successor_notification_failure: Option<SuccessorReceipt>,
    eq_hooks: EqMailbox,
}
static NEXT: AtomicU64 = AtomicU64::new(0);
fn next() -> Result<u64, DeviceControlError> {
    NEXT.try_update(Ordering::AcqRel, Ordering::Acquire, |v| v.checked_add(1))
        .map(|v| v + 1)
        .map_err(|_| DeviceControlError::Exhausted)
}
/// Copied original-task startup state for bounded diagnostics. No retained
/// owner references, polling, output/DSP grant or queue consumption is created.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct StartupDiagnostic {
    pub snapshot_generation: u64,
    pub pending: bool,
    pub live_generation: Option<u64>,
    pub current_ready: bool,
    pub target_desired: Option<DesiredState>,
    pub task: Option<s::serial::StartupDiagnostic>,
}
pub struct DevicePlayback<O: s::OutputFactory = crate::platform::output_events::Factory> {
    state: Mutex<State<O>>,
}
impl DevicePlayback {
    pub fn new_for_application(
        engine: app_engine::Handle,
        request: OpenRequest,
    ) -> Result<Self, DeviceControlError> {
        Self::with_output_factory(
            engine,
            request.endpoint,
            Box::new(|endpoint, generation| {
                crate::platform::output_events::Factory::new(
                    match endpoint {
                        EndpointPolicy::Default => None,
                        EndpointPolicy::Pinned(v) => Some(v.clone()),
                    },
                    generation,
                )
                .map_err(Into::into)
            }),
        )
    }
}
impl<O: s::OutputFactory> DevicePlayback<O> {
    /// Queue orchestration must first retire the old task, reconcile its actual
    /// consumed source, then commit its collection transition before admission.
    /// This return acknowledges a request only; target_status is the validation
    /// receipt. A live/queued successor cannot be replaced by changing a stamp.
    pub fn admit_target(
        &mut self,
        source: &LibrarySource,
        request: TargetRequest,
    ) -> Result<TargetStamp, DeviceControlError> {
        self.admit_target_qualified(source,request,None)
    }
    pub(crate) fn admit_target_qualified(
        &mut self,source:&LibrarySource,request:TargetRequest,
        qualification:Option<&s::probe::Qualification>,
    )->Result<TargetStamp,DeviceControlError>{
        use std::os::windows::ffi::OsStrExt;
        let mut state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        state.poll();
        state.admit()?;
        if state.live.is_some() || state.pending.is_some() || state.retiring_target.is_some() {
            return Err(DeviceControlError::SuccessorQueue(s::Fault::Transport(
                super::typed_transport::Error::Busy,
            )));
        }
        let fresh = matches!(
            request.reason,
            TransitionReason::FreshStart
                | TransitionReason::ApplyEqualizer
                | TransitionReason::ManualSkip
                | TransitionReason::LaunchRestore
        );
        let capture = match (fresh, request.processing) {
            (true, TargetProcessing::Fresh(c)) | (false, TargetProcessing::Retained(c)) => c,
            _ => return Err(DeviceControlError::StaleDspIntent),
        };
        let initial_dsp_setup = capture.initial_setup()?;
        capture
            .settings
            .validate()
            .map_err(|_| DeviceControlError::InvalidSource)?;
        if let Some(output) = capture.output {
            output
                .validate()
                .map_err(|_| DeviceControlError::InvalidGain)?;
        }
        if request.operation == 0
            || request.membership_revision == 0
            || request.query_revision == 0
            || source
                .technical
                .stream
                .total_frames
                .is_some_and(|end| request.frame > end)
        {
            return Err(DeviceControlError::InvalidSource);
        }
        let observation = crate::import_source::IdentifiedSource {
            path: source.path.clone(),
            path_bytes: source
                .path
                .as_os_str()
                .encode_wide()
                .flat_map(u16::to_le_bytes)
                .collect(),
            path_key: source.path_key.clone(),
            size: source.file_bytes,
            mtime_ns: source.modified_ns,
        };
        if !source.technical.matches(&observation) {
            return Err(DeviceControlError::InvalidSource);
        }
        // Source identity is independent of a fresh DSP/output capture. Preserve
        // verified duration/session across same-source Stop/replay as well as Resume.
        let retained_session = state
            .selected
            .as_ref()
            .filter(|old| {
                old.track == source.anchor.id().get() as u64
                    && old.observation == observation
                    && old
                        .facts
                        .stream
                        .fingerprint()
                        .ok()
                        .zip(source.technical.stream.fingerprint().ok())
                        .is_some_and(|(a, b)| a == b)
            })
            .map(|old| old.session);
        let retained_seek=retained_session.and_then(|_|state.selected.as_ref().and_then(|s|s.seek_supported))
            .or_else(||qualification.filter(|q|state.engine.probe().accepts_seek(q,&source.technical)).map(|_|true));
        if request.frame!=0&&!retained_seek.unwrap_or(source.technical.stream.backend==crate::metadata::technical::Backend::Symphonia){return Err(DeviceControlError::SeekUnavailable);}
        let retained_duration = retained_session.and(state.snapshot.duration_frames);
        let retained_played = if retained_session.is_some() {
            state.snapshot.played_position_frames
        } else {
            0
        };
        let stamp = TargetStamp {
            operation: request.operation,
            generation: next()?,
            source_session: match retained_session {
                Some(session) => session,
                None => next()?,
            },
        };
        state.selected = Some(Selection {
            seek_supported:retained_seek,
            track: source.anchor.id().get() as u64,
            observation,
            facts: source.technical.as_ref().clone(),
            session: stamp.source_session,
            membership: request.membership_revision,
            query: request.query_revision,
        });
        state.target = Some((stamp, request.frame, request.desired));
        state.control_origin = None;
        state.last_task_retirement = None;
        state.settings = capture.settings;
        state.output_setup = capture.output;
        state.initial_dsp_setup = initial_dsp_setup;
        state.paused = request.desired == DesiredState::Paused;
        state.paused_target = (request.desired != DesiredState::Playing).then_some(request.frame);
        state.reset_after_stop = false;
        state.snapshot.generation = stamp.generation;
        state.snapshot.source_session = stamp.source_session;
        state.snapshot.source_sample_rate = source.technical.stream.sample_rate;
        state.snapshot.duration_frames = source.technical.stream.total_frames.or(retained_duration);
        state.snapshot.played_position_frames = retained_played;
        state.snapshot.clock_available = false;
        state.snapshot.failure = None;
        state.snapshot.requested_position_frames = Some(request.frame);
        state.snapshot.state = DeviceState::Opening;
        state.failure_detail = None;
        state.interruption = None;
        state.pending = Some(Pending {
            generation: stamp.generation,
            target: Target::Exact(request.frame),
            settings: capture.settings,
        });
        state.poll();
        Ok(stamp)
    }
    pub fn target_status(&self, stamp: TargetStamp) -> TargetStatus {
        let mut state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        state.poll();
        let Some((current, frame, desired)) = state.target else {
            return TargetStatus::Superseded;
        };
        if current != stamp || state.snapshot.generation != stamp.generation || state.closing {
            return TargetStatus::Superseded;
        }
        if let Some(failure) = state.snapshot.failure {
            return TargetStatus::Failed(failure);
        }
        if state.live.is_none() && state.snapshot.state == DeviceState::Ended {
            return TargetStatus::Ended {
                frame: state.snapshot.position_frames,
            };
        }
        if state.live.as_ref().is_some_and(|live| {
            live.generation == stamp.generation
                && live.notification_error.is_none()
                && if desired == DesiredState::Playing {
                    live.port.applied()
                } else {
                    live.port.target_ready()
                }
        }) {
            TargetStatus::Ready { frame, desired }
        } else {
            TargetStatus::Pending
        }
    }
    /// Actual provider/seek/buffering/DSP validation, before first Write/Start.
    /// Startup registration must not wait for Playing/Applied to obtain it.
    pub fn target_prepared(&self, stamp: TargetStamp) -> bool {
        let mut state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        state.poll();
        state.target.is_some_and(|(current, _, _)| current == stamp)
            && state.snapshot.generation == stamp.generation
            && !state.closing
            && !state.fatal
            && state.snapshot.failure.is_none()
            && state.live.as_ref().is_some_and(|live| {
                live.generation == stamp.generation
                    && live.ready.is_some()
                    && live.notification_error.is_none()
                    && live.port.target_ready()
            })
    }
    /// Resume a validated paused/stopped target without a second source/config
    /// admission. A failed notification owns the released gate; never resubmit.
    pub fn play_admitted_target(&mut self, stamp: TargetStamp) -> Result<(), DeviceControlError> {
        let mut state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        state.poll();
        state.admit()?;
        let Some((current, frame, desired)) = state.target else {
            return Err(DeviceControlError::NoSource);
        };
        if current != stamp
            || state.snapshot.generation != stamp.generation
            || desired == DesiredState::Playing
        {
            return Err(DeviceControlError::StaleOutputIntent);
        }
        let live = state.live.as_ref().ok_or(DeviceControlError::NoSource)?;
        if !live.port.target_ready() {
            return Err(DeviceControlError::StaleOutputIntent);
        }
        let notification = live.port.play_prepared();
        state.target = Some((stamp, frame, DesiredState::Playing));
        state.paused = false;
        state.paused_target = None;
        state.snapshot.state = DeviceState::Opening;
        if let Err(error) = notification {
            let live = state.live.as_mut().unwrap();
            live.notification_error.get_or_insert(error);
            live.cancellation_notification_error = live.port.request_stop().err();
            state.fail(s::Fault::Transport(error));
            return Err(DeviceControlError::SuccessorQueue(s::Fault::Transport(
                error,
            )));
        }
        Ok(())
    }
    /// Cancels the complete output task, including any already accepted Next.
    /// Until retirement_status returns reusable=true, stale B may still have
    /// consumed audio. Its final cursor decides A/B attribution, never selection.
    pub fn retire_target(
        &mut self,
        operation: u64,
        expected_generation: u64,
    ) -> Result<RetirementStamp, DeviceControlError> {
        self.retire_target_checked(operation, expected_generation, None)
    }
    pub(crate) fn retire_playing_target(
        &mut self,
        operation: u64,
        generation: u64,
        source_session: u64,
    ) -> Result<RetirementStamp, DeviceControlError> {
        self.retire_target_checked(operation, generation, Some(source_session))
    }
    fn retire_target_checked(
        &mut self,
        operation: u64,
        expected_generation: u64,
        playing_source: Option<u64>,
    ) -> Result<RetirementStamp, DeviceControlError> {
        let mut state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        state.poll();
        state.admit()?;
        if operation == 0
            || state.snapshot.generation != expected_generation
            || state.retiring_target.is_some()
        {
            return Err(DeviceControlError::StaleOutputIntent);
        }
        if let Some(source) = playing_source {
            if state.snapshot.source_session != source
                || !matches!(state.snapshot.state, DeviceState::Playing | DeviceState::Draining)
                || state.live.as_ref().is_none_or(|live| {
                    live.generation != expected_generation || !live.port.applied() || live.port.ended()
                })
            {
                return Err(DeviceControlError::StaleOutputIntent);
            }
            state.resume_target()?;
        }
        let stamp = RetirementStamp {
            operation,
            generation: next()?,
        };
        state.target = None;
        state.pending = None;
        state.output_setup = None;
        state.initial_dsp_setup = None;
        state.reset_after_stop = false;
        state.paused_target = None;
        state.retiring_target = Some(stamp);
        state.snapshot.generation = stamp.generation;
        state.paused = false;
        if let Some(live) = &mut state.live {
            let stop = if playing_source.is_some() {
                live.port.request_stop_for_settings_restart()
            } else {
                live.port.request_stop()
            };
            live.cancellation_notification_error = stop.err();
            state.snapshot.state = DeviceState::StoppingIO;
        } else {
            let receipt = state.last_task_retirement.map(|old| TargetRetirement {
                stamp,
                control_origin: state.control_origin,
                ..old
            });
            state.target_retirement = Some(
                receipt.unwrap_or(TargetRetirement {
                    stamp,
                    retired_generation: expected_generation,
                    source_session: state.snapshot.source_session,
                    consumed_identity: None,
                    validated_frame: None,
                    control_origin: state.control_origin,
                    consumed_frame: state
                        .snapshot
                        .clock_available
                        .then_some(state.snapshot.played_position_frames),
                    output_stop_acknowledged: state.snapshot.output_stop_acknowledged,
                    io_completed: state.snapshot.worker_completed,
                    // No output task was acquired; absence is not an original join.
                    output_owner_joined: false,
                    reusable: true,
                    notification_error: None,
                }),
            );
            state.retiring_target = None;
            state.snapshot.state = DeviceState::Stopped;
        }
        state.poll();
        Ok(stamp)
    }
    /// Route original cleanup independently of the newer UI/control generation.
    /// This is ownership identity only, never return/Applied/reuse authority.
    pub(crate) fn owns_output_epoch(&self, epoch: u64) -> bool {
        let mut state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        state.poll();
        state
            .live
            .as_ref()
            .is_some_and(|live| live.generation == epoch)
            || state
                .last_task_retirement
                .is_some_and(|receipt| receipt.retired_generation == epoch)
    }
    /// Actual original-task receipt retained by its original facade. None before
    /// real task completion; default Stopped/worker_completed cannot create it.
    /// Keep source I/O, output join/ACK and safe reuse as separate receipt facts.
    pub(crate) fn original_task_retirement(&self, epoch: u64) -> Option<TargetRetirement> {
        let mut state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        state.poll();
        state
            .last_task_retirement
            .filter(|receipt| receipt.retired_generation == epoch)
    }
    pub fn retirement_status(&self, stamp: RetirementStamp) -> Option<TargetRetirement> {
        let mut state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        state.poll();
        state
            .target_retirement
            .filter(|receipt| receipt.stamp == stamp)
    }
    pub(crate) fn retired_terminal_boundary(
        &self,
        stamp: RetirementStamp,
    ) -> Option<TerminalBoundaryReceipt> {
        let state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        state.terminal_boundary.filter(|receipt| receipt.retirement.stamp == stamp)
    }
    /// Install from the existing application owner before Play; no callback into
    /// Application runs while holding this State lock or on decoder/render.
    pub(crate) fn enable_eq_lifecycle(&self) -> Result<(), EqLifecycleError> {
        let mut state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        if state.eq_hooks.enabled {
            return Ok(());
        }
        if state.live.is_some() || state.pending.is_some() {
            return Err(EqLifecycleError::Busy);
        }
        state.eq_hooks.enabled = true;
        Ok(())
    }
    /// A leased immutable event: repeated takes return it until exact ACK.
    /// Does not poll clocks. Retirement may outrank a Busy Ready on a later tick.
    pub(crate) fn take_eq_event(&self) -> Option<Arc<EqPlaybackEvent>> {
        self.state
            .lock()
            .unwrap_or_else(|v| v.into_inner())
            .eq_hooks
            .take()
    }
    pub(crate) fn ack_eq_event(&self, key: EqEventKey) -> Result<(), EqLifecycleError> {
        self.state
            .lock()
            .unwrap_or_else(|v| v.into_inner())
            .eq_hooks
            .ack(key)
    }
    /// Drain/ACK from Owner::poll_retirement BEFORE consuming this playback in
    /// join_with_snapshot. PendingCompiler leaves the same proof owned here.
    pub(crate) fn eq_lifecycle_pending(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|v| v.into_inner())
            .eq_hooks
            .pending()
    }
    pub(crate) fn eq_lifecycle_error(&self) -> Option<EqLifecycleError> {
        self.state
            .lock()
            .unwrap_or_else(|v| v.into_inner())
            .eq_hooks
            .error
    }
    /// Control-owner-only transfer of the dedicated lane. Its replies remain
    /// separate from transport/retirement and cannot change playback epochs.
    pub fn take_dsp_lane(
        &self,
    ) -> Option<super::typed_transport::Result<super::typed_transport::dsp::Port>> {
        self.state
            .lock()
            .unwrap_or_else(|v| v.into_inner())
            .live
            .as_ref()
            .and_then(|live| live.port.take_dsp())
    }
    /// Two-phase in-source preparation on the original decoder worker. The
    /// returned facts/ID are prospective; no native or audible receipt is implied.
    pub(crate) fn prepare_float_bridge(
        &self,
        identity: pcm::Identity,
        intent: crate::eq_contract::ProcessingIntent,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<
        (
            s::serial::ContinuationReceipt,
            std::sync::mpsc::Receiver<
                super::typed_transport::Result<super::typed_transport::worker::PreparedBridge>,
            >,
        ),
        DeviceControlError,
    > {
        let state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        if state.closing || state.fatal {
            return Err(DeviceControlError::Closed);
        }
        let live = state.live.as_ref().ok_or(DeviceControlError::NoSource)?;
        if live.generation != identity.output_epoch {
            return Err(DeviceControlError::StaleDspIntent);
        }
        live.port
            .prepare_float_bridge(identity, intent, wake)
            .map_err(DeviceControlError::SuccessorQueue)
    }
    pub(crate) fn commit_float_bridge(
        &self,
        identity: pcm::Identity,
        serial: crate::eq_contract::CutoverSerial,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<
        (
            s::serial::ContinuationReceipt,
            std::sync::mpsc::Receiver<super::typed_transport::Result<bool>>,
        ),
        DeviceControlError,
    > {
        let state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        if state.closing || state.fatal {
            return Err(DeviceControlError::Closed);
        }
        let live = state.live.as_ref().ok_or(DeviceControlError::NoSource)?;
        if live.generation != identity.output_epoch {
            return Err(DeviceControlError::StaleDspIntent);
        }
        live.port
            .commit_float_bridge(serial, wake)
            .map_err(DeviceControlError::SuccessorQueue)
    }
    pub(crate) fn discard_float_bridge(
        &self,
        identity: pcm::Identity,
        serial: crate::eq_contract::CutoverSerial,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<
        (
            s::serial::ContinuationReceipt,
            std::sync::mpsc::Receiver<super::typed_transport::Result<()>>,
        ),
        DeviceControlError,
    > {
        let state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        let live = state.live.as_ref().ok_or(DeviceControlError::NoSource)?;
        if live.generation != identity.output_epoch {
            return Err(DeviceControlError::StaleDspIntent);
        }
        live.port
            .discard_float_bridge(serial, wake)
            .map_err(DeviceControlError::SuccessorQueue)
    }
    /// The same facade/authority/retirement path accepts a deterministic output
    /// adapter for focused tests. Production supplies the native factory above.
    pub fn with_output_factory(
        engine: s::engine::Handle<O>,
        endpoint: EndpointPolicy,
        open: OutputFactory<O>,
    ) -> Result<Self, DeviceControlError> {
        Ok(Self {
            state: Mutex::new(State {
                control_origin: None,
                target: None,
                retiring_target: None,
                target_retirement: None,
                last_task_retirement: None,
                terminal_boundary: None,
                #[cfg(test)]
                terminal_diagnostic: None,
                discard_issued: None,
                discard_completed: None,
                discard_acknowledged: None,
                engine,
                open,
                endpoint,
                selected: None,
                live: None,
                pending: None,
                settings: AudioSettings::default(),
                paused: false,
                closing: false,
                fatal: false,
                applied: None,
                description: "No active decoder or output plan.".into(),
                gain: 0.0,
                output_setup: None,
                initial_dsp_setup: None,
                failed_retirement: None,
                paused_target: None,
                reset_after_stop: false,
                failure_detail: None,
                terminal_failure: None,
                continuous: false,
                require_boundary_registration: false,
                interruption: None,
                successor_receipt: None,
                successor_notification_failure: None,
                eq_hooks: EqMailbox::default(),
                snapshot: DeviceSnapshot {
                    generation: 0,
                    source_session: 0,
                    duration_frames: None,
                    source_sample_rate: 0,
                    device_generation: 0,
                    state: DeviceState::Stopped,
                    position_frames: 0,
                    played_position_frames: 0,
                    requested_position_frames: None,
                    preparation: None,
                    seek_available: false,
                    clock_available: false,
                    output_stop_acknowledged: true,
                    worker_completed: true,
                    failure: None,
                    teardown_failure: None,
                    output: None,
                    silent_frames: 0,
                    starvation_frames: 0,
                    padding_frames: 0,
                    submitted_content_frames: 0,
                },
            }),
        })
    }
    /// Control-side composition; all engine start/target/recovery paths capture
    /// this same original gate before their asynchronous graph construction.
    pub(crate) fn install_session_construction_gate(
        &self,
        gate: Arc<dyn s::construction::Gate>,
    ) -> Result<(), DeviceControlError> {
        self.state
            .lock()
            .map_err(|_| DeviceControlError::Closed)?
            .engine
            .install_construction_gate(gate)
            .map_err(DeviceControlError::SuccessorQueue)
    }
    pub fn capture_settings(&self, settings: AudioSettings) -> Result<(), DeviceControlError> {
        settings
            .validate()
            .map_err(|_| DeviceControlError::InvalidSource)?;
        self.state
            .lock()
            .unwrap_or_else(|v| v.into_inner())
            .settings = settings;
        Ok(())
    }
    pub fn enable_continuous(&self) {
        self.state
            .lock()
            .unwrap_or_else(|v| v.into_inner())
            .continuous = true;
    }
    /// Queue composition opts in while idle, before the original task exists.
    /// This alone never activates policy or authorizes a successor.
    pub fn require_boundary_registration(&self) -> Result<(), DeviceControlError> {
        let mut state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        state.admit()?;
        if !state.continuous || state.live.is_some() || state.pending.is_some() {
            return Err(DeviceControlError::Exhausted);
        }
        state.require_boundary_registration = true;
        Ok(())
    }
    pub fn needs_successor(&self) -> bool {
        let state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        state.continuous
            && state.discard_issued.is_none()
            && !state.eq_hooks.blocks_successor()
            && !state.closing
            && !state.fatal
            && state.pending.is_none()
            && !state.paused
            && state
                .target
                .is_none_or(|(_, _, desired)| desired == DesiredState::Playing)
            && state.live.as_ref().is_some_and(|live| {
                live.generation == state.snapshot.generation
                    && (!live.decision_sent || live.exhaustion_obsolete())
            })
    }
    pub fn handoff_interruption(&self) -> Option<super::typed_transport::Error> {
        self.state
            .lock()
            .unwrap_or_else(|v| v.into_inner())
            .interruption
    }
    pub fn terminal_boundary_receipt(&self) -> Option<TerminalBoundaryReceipt> {
        let state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        state.terminal_boundary.filter(|r| {
            r.retirement.retired_generation == state.snapshot.generation
                && r.identity.source_generation == state.snapshot.source_session
                && !state.paused
                && !state.closing
                && !state.fatal
                && state.pending.is_none()
                && state
                    .target
                    .is_none_or(|(_, _, d)| d == DesiredState::Playing)
                && (state.snapshot.state == DeviceState::Ended
                    || (r.interruption.is_some()
                        && r.interruption == state.interruption
                        && state.snapshot.state == DeviceState::Error))
        })
    }
    #[cfg(test)]
    pub(crate) fn test_terminal_retirement_diagnostic(&self) -> String {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        format!(
            "stored={:?} paused={} fatal={} pending={} closing={} target={:?} report={:?}",
            state.terminal_boundary,
            state.paused,
            state.fatal,
            state.pending.is_some(),
            state.closing,
            state.target,
            state.terminal_diagnostic
        )
    }
    #[cfg(test)]
    pub(crate) fn test_render_ended_signal(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .live
            .as_ref()
            .is_some_and(|live| live.port.ended())
    }
    /// Borrow original live-task scalars only. Never polls/consumes retirement,
    /// clones owners, signals work or changes a decoder/output outcome.
    #[cfg(test)]
    pub(crate) fn decoder_outcome_diagnostic(&self) -> Option<s::serial::DecoderOutcomeSnapshot> {
        let state = self.state.lock().ok()?;
        state
            .live
            .as_ref()
            .map(|live| live.port.decoder_outcome_diagnostic())
    }
    /// Latest accepted receipt, including its original wake error, survives
    /// retirement. Rejected queue attempts never replace it. No polling/retry.
    pub fn successor_receipt(&self) -> Option<SuccessorReceipt> {
        self.state
            .lock()
            .unwrap_or_else(|v| v.into_inner())
            .successor_receipt
    }
    /// First failed notification and its admission identity. Later accepted
    /// work and retirement faults cannot overwrite the original error.
    pub fn successor_notification_failure(&self) -> Option<SuccessorReceipt> {
        self.state
            .lock()
            .unwrap_or_else(|v| v.into_inner())
            .successor_notification_failure
    }
    /// Original physical task handle, prepared before decoder/output run. Root
    /// serializes its registration against both frontend action admission sites;
    /// original SQL proof owns its separate registration before activation.
    pub fn boundary_handle(&self) -> Option<Arc<super::typed_transport::boundary::Session>> {
        let state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        state.live.as_ref().map(|live| live.port.boundary_handle())
    }
    /// Original current source/Ready identity, for non-render Queue proof
    /// capture. A consumed promotion racing the application's projection is a
    /// refusal; never bind the preceding source's SQL facts to a later segment.
    pub fn capture_boundary_predecessor(
        &self,
        source: &LibrarySource,
    ) -> Option<(
        Arc<super::typed_transport::boundary::Session>,
        pcm::Identity,
        super::typed_transport::boundary::Snapshot,
    )> {
        let mut state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        state.poll();
        let live = state.live.as_ref()?;
        let ready = live.ready.as_ref()?;
        let boundary = live.port.boundary_handle();
        let expected = boundary.gate.snapshot();
        (live.generation == state.snapshot.generation
            && live.selection.session == state.snapshot.source_session
            && ready.identity.source_generation == live.selection.session
            && live.selection.track == source.anchor.id().get() as u64
            && live.selection.facts == *source.technical
            && live.selection.observation.path == source.path
            && live.selection.observation.path_key == source.path_key
            && live.selection.observation.size == source.file_bytes
            && live.selection.observation.mtime_ns == source.modified_ns)
            .then_some((boundary, ready.identity, expected))
    }
    /// Send captured Queue proof through the original decoder's sole SQL lane.
    /// The receiver belongs to this admission even after failed wake/Stop.
    pub fn register_boundary_proof(
        &self,
        generation: u64,
        identity: pcm::Identity,
        expected: super::typed_transport::boundary::Snapshot,
        track: crate::query::TrackId,
        facts: crate::metadata::technical::Facts,
        proof: crate::worker::playback_authority::BoundaryProof,
    ) -> Result<
        (
            s::serial::ContinuationReceipt,
            std::sync::mpsc::Receiver<
                Result<
                    crate::worker::playback_authority::BoundaryRegistrationReceipt,
                    crate::worker::LibraryError,
                >,
            >,
        ),
        DeviceControlError,
    > {
        let mut state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        state.poll();
        state.admit()?;
        let live = state.live.as_ref().ok_or(DeviceControlError::NoSource)?;
        let boundary = live.port.boundary_handle();
        if live.generation != generation
            || live.ready.as_ref().map(|r| r.identity) != Some(identity)
            || live.selection.track != track.get() as u64
            || live.selection.facts != facts
            || boundary.gate.snapshot() != expected
            || expected.authorization() != proof.authorization
            || !std::sync::Weak::ptr_eq(&proof.session, &Arc::downgrade(&boundary))
        {
            return Err(DeviceControlError::Exhausted);
        }
        live.port
            .register_boundary(track, facts, proof)
            .map_err(DeviceControlError::SuccessorQueue)
    }
    /// Caller has registered this exact generation under original authority.
    /// This is an integration port, not permission inferred from a later query.
    pub fn activate_boundary_policy(
        &self,
        generation: u64,
        policy: Arc<super::typed_transport::boundary::Policy>,
    ) -> Result<(), DeviceControlError> {
        let state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        let live = state.live.as_ref().ok_or(DeviceControlError::NoSource)?;
        if live.generation != generation || live.decision_sent {
            return Err(DeviceControlError::Exhausted);
        }
        live.port
            .activate_boundary_policy(policy)
            .map_err(|e| DeviceControlError::SuccessorQueue(s::Fault::Transport(e)))
    }
    /// A single SQL-resolved candidate; selected/Now Playing remains consumed A.
    /// Ok is queue acceptance, including a failed wake (see successor_receipt).
    /// Err means no admission. Never retry accepted work to repair notification.
    pub fn queue_successor(
        &self,
        source: Option<&LibrarySource>,
        membership: u64,
        query: u64,
    ) -> Result<Option<u64>, DeviceControlError> {
        self.queue_successor_mode(source, membership, query, false, None)
    }
    /// Original Queue/SQL issuer must carry the serial/policy captured by its
    /// successful registration. Never reread a newer gate serial to bless an
    /// older source/neighbor result after authority invalidation.
    pub fn queue_authorized_successor(
        &self,
        source: &LibrarySource,
        membership: u64,
        query: u64,
        authorization: u64,
        policy: super::typed_transport::boundary::PolicyWord,
    ) -> Result<Option<u64>, DeviceControlError> {
        self.queue_successor_mode(
            Some(source),
            membership,
            query,
            false,
            Some((authorization, policy)),
        )
    }
    /// Invalidate and transfer cleanup of the exact original uncommitted B.
    /// Accepted work is retained even if notification fails. Root keeps its B
    /// projection/pin until actual Completed or actual joined TaskRetired.
    pub fn discard_authorized_successor(
        &self,
        source: u64,
    ) -> Result<CandidateDiscardAdmission, DeviceControlError> {
        use super::typed_transport::boundary::{Revocation, State as B};
        let mut state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        state.poll();
        if let Some(live) = &state.live {
            if let Some(discard) = live.discard {
                if discard.ticket.source == source {
                    return Ok(discard);
                }
            }
        }
        state.admit()?;
        if state.discard_issued.is_some() {
            return Err(DeviceControlError::SuccessorQueue(s::Fault::Transport(
                super::typed_transport::Error::Busy,
            )));
        }
        let live = state.live.as_mut().ok_or(DeviceControlError::NoSource)?;
        if live.restart_after_drain || live.successor.as_ref().is_none_or(|s| s.session != source) {
            return Err(DeviceControlError::InvalidSource);
        }
        let boundary = live.port.boundary_handle();
        if !boundary.enabled() {
            return Err(DeviceControlError::Exhausted);
        }
        match boundary
            .gate
            .invalidate()
            .map_err(|_| DeviceControlError::Exhausted)?
        {
            Revocation::Revoked => (),
            Revocation::Irrevocable(snapshot) if snapshot.state() == B::PolicyDraining => (),
            _ => return Err(DeviceControlError::Exhausted),
        }
        let receipt = live
            .port
            .discard_successor(source)
            .map_err(DeviceControlError::SuccessorQueue)?;
        let admission = CandidateDiscardAdmission {
            ticket: CandidateDiscardTicket {
                generation: live.generation,
                source,
            },
            notification_error: receipt.notification_error,
        };
        live.discard = Some(admission);
        state.discard_issued = Some(admission.ticket);
        Ok(admission)
    }
    pub fn successor_discard_status(
        &self,
        ticket: CandidateDiscardTicket,
    ) -> CandidateDiscardStatus {
        let mut state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        state.poll();
        if state.discard_issued != Some(ticket) {
            return CandidateDiscardStatus::Stale;
        }
        if state.discard_completed == Some(ticket) {
            return CandidateDiscardStatus::Completed;
        }
        if let Some(retirement) = state
            .last_task_retirement
            .filter(|r| r.retired_generation == ticket.generation)
        {
            return CandidateDiscardStatus::TaskRetired(retirement);
        }
        if let Some(live) = &state.live {
            let b = live.port.boundary_handle();
            if b.unopened_discarded(ticket.source) {
                return CandidateDiscardStatus::CanceledBeforeOpen {
                    processing_acknowledged: b.processing_discarded(ticket.source),
                };
            }
            return CandidateDiscardStatus::Pending {
                native_io_retired: b.native_discarded(ticket.source),
                render_returned: b.render_discarded(ticket.source),
                processing_acknowledged: b.processing_discarded(ticket.source),
            };
        }
        CandidateDiscardStatus::Pending {
            native_io_retired: false,
            render_returned: false,
            processing_acknowledged: false,
        }
    }
    /// Original processing issuer only, AFTER cancel/join of B's actual jobs,
    /// returned B processing packets/banks and disposition of obsolete Ready.
    /// Read-only B context may remain until the subsequent actual binding
    /// receipt; root releases it before the final consumption ACK. Merely
    /// observing a gate, cancellation request or output timeout is insufficient.
    pub fn acknowledge_successor_processing_cleanup(&self, ticket: CandidateDiscardTicket) -> bool {
        let mut state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        state.poll();
        if state.discard_issued != Some(ticket) || state.eq_hooks.pending() {
            return false;
        }
        let Some(live) = state
            .live
            .as_ref()
            .filter(|l| l.generation == ticket.generation)
        else {
            return false;
        };
        let b = live.port.boundary_handle();
        if !b.native_discarded(ticket.source) && !b.unopened_discarded(ticket.source) {
            return false;
        }
        b.acknowledge_processing_discard(ticket.source);
        true
    }
    /// Root's explicit consumption ACK, after releasing its exact B projection
    /// and processing owners. No newer candidate may acquire their place early.
    pub fn acknowledge_successor_discard(&self, ticket: CandidateDiscardTicket) -> bool {
        let mut state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        state.poll();
        if state.discard_issued.is_none() && state.discard_acknowledged == Some(ticket) {
            return true;
        }
        if state.discard_issued != Some(ticket) {
            return false;
        }
        let joined = state.last_task_retirement.is_some_and(|r| {
            r.retired_generation == ticket.generation
                && r.reusable
                && r.io_completed
                && r.output_owner_joined
                && r.output_stop_acknowledged
        });
        if state.discard_completed != Some(ticket) && !joined {
            return false;
        }
        state.discard_issued = None;
        state.discard_completed = None;
        state.discard_acknowledged = Some(ticket);
        if let Some(live) = &mut state.live {
            if live.generation == ticket.generation {
                let b = live.port.boundary_handle();
                live.decision_sent = b.physical_finished()
                    || !matches!(
                        b.gate.snapshot().state(),
                        super::typed_transport::boundary::State::Ineligible
                            | super::typed_transport::boundary::State::Eligible
                    );
            }
        }
        true
    }
    pub fn successor_discard_acknowledged(&self, ticket: CandidateDiscardTicket) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|v| v.into_inner())
            .discard_acknowledged
            == Some(ticket)
    }
    /// Reuse the exact already prepared B after the original Queue/SQL issuer
    /// has revalidated its complete membership/source proof under this serial.
    /// No new decoder, source identity, handoff ticket or output is acquired.
    pub fn rebind_authorized_successor(
        &self,
        source: &LibrarySource,
        membership: u64,
        query: u64,
        authorization: u64,
        policy: super::typed_transport::boundary::PolicyWord,
    ) -> Result<SuccessorReceipt, DeviceControlError> {
        let mut state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        state.poll();
        state.admit()?;
        if state.discard_issued.is_some() {
            return Err(DeviceControlError::Exhausted);
        }
        if state.paused
            || state
                .target
                .is_some_and(|(_, _, d)| d != DesiredState::Playing)
        {
            return Err(DeviceControlError::Exhausted);
        }
        let live = state.live.as_ref().ok_or(DeviceControlError::NoSource)?;
        let original = live
            .successor
            .as_ref()
            .ok_or(DeviceControlError::NoSource)?;
        if live.generation != state.snapshot.generation
            || live.restart_after_drain
            || original.track != source.anchor.id().get() as u64
            || original.membership != membership
            || original.query != query
            || original.facts != *source.technical
            || original.observation.path != source.path
            || original.observation.path_key != source.path_key
            || original.observation.size != source.file_bytes
            || original.observation.mtime_ns != source.modified_ns
        {
            return Err(DeviceControlError::InvalidSource);
        }
        let predecessor = live.ready.as_ref().ok_or(DeviceControlError::Exhausted)?;
        let (receipt, ticket) = if let Some(successor) = live.successor_ready.as_ref() {
            (
                live.port
                    .rebind_successor(super::typed_transport::SuccessorAuthorization {
                        serial: authorization,
                        predecessor: predecessor.identity,
                        successor: successor.identity,
                        policy,
                    })
                    .map_err(DeviceControlError::SuccessorQueue)?,
                successor.identity.handoff_ticket,
            )
        } else {
            (
                live.port
                    .rebind_pending_successor(
                        original.session,
                        authorization,
                        policy,
                        predecessor.identity,
                    )
                    .map_err(DeviceControlError::SuccessorQueue)?,
                live.successor_ticket
                    .ok_or(DeviceControlError::InvalidSource)?,
            )
        };
        let receipt = SuccessorReceipt {
            output_generation: live.generation,
            source_session: Some(original.session),
            ticket: Some(ticket),
            notification_error: receipt.notification_error,
        };
        if receipt.notification_error.is_some() {
            state.successor_notification_failure.get_or_insert(receipt);
        }
        state.successor_receipt = Some(receipt);
        Ok(receipt)
    }
    /// Accept the candidate once, but transfer only Finish to the old session.
    /// Startup-only processing cannot authorize B PCM in A's render owner.
    pub(crate) fn queue_successor_after_drain(
        &self,
        source: &LibrarySource,
        membership: u64,
        query: u64,
    ) -> Result<Option<u64>, DeviceControlError> {
        self.queue_successor_mode(Some(source), membership, query, true, None)
    }
    fn queue_successor_mode(
        &self,
        source: Option<&LibrarySource>,
        membership: u64,
        query: u64,
        restart_after_drain: bool,
        authorization: Option<(u64, super::typed_transport::boundary::PolicyWord)>,
    ) -> Result<Option<u64>, DeviceControlError> {
        use std::os::windows::ffi::OsStrExt;
        let mut state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        state.poll();
        state.admit()?;
        if state.discard_issued.is_some() {
            return Err(DeviceControlError::Exhausted);
        }
        if source.is_some() && state.eq_hooks.blocks_successor() {
            return Err(DeviceControlError::Exhausted);
        }
        let generation = state.snapshot.generation;
        if state.paused
            || state
                .target
                .is_some_and(|(_, _, desired)| desired != DesiredState::Playing)
        {
            return Err(DeviceControlError::Exhausted);
        }
        let gain = state.gain;
        let live = state.live.as_mut().ok_or(DeviceControlError::NoSource)?;
        if live.generation != generation || (live.decision_sent && !live.exhaustion_obsolete()) {
            return Err(DeviceControlError::Exhausted);
        }
        let Some(source) = source else {
            let boundary = live.port.boundary_handle();
            let exhausted = boundary
                .enabled()
                .then(|| boundary.policy().unwrap().load());
            let receipt = if exhausted.is_some() {
                live.port.prepare_exhaustion()
            } else {
                live.port.continue_with(None)
            }
            .map_err(DeviceControlError::SuccessorQueue)?;
            live.logical_exhaustion = exhausted;
            live.decision_sent = true;
            let receipt = SuccessorReceipt {
                output_generation: generation,
                source_session: None,
                ticket: None,
                notification_error: receipt.notification_error,
            };
            if receipt.notification_error.is_some() {
                state.successor_notification_failure.get_or_insert(receipt);
            }
            state.successor_receipt = Some(receipt);
            return Ok(None);
        };
        let id = next()?;
        let ticket = live.next_ticket;
        let following_ticket = ticket.checked_add(1).ok_or(DeviceControlError::Exhausted)?;
        let observation = crate::import_source::IdentifiedSource {
            path: source.path.clone(),
            path_bytes: source
                .path
                .as_os_str()
                .encode_wide()
                .flat_map(u16::to_le_bytes)
                .collect(),
            path_key: source.path_key.clone(),
            size: source.file_bytes,
            mtime_ns: source.modified_ns,
        };
        if !source.technical.matches(&observation) {
            return Err(DeviceControlError::InvalidSource);
        }
        let selection = Selection {
            seek_supported:None,
            track: source.anchor.id().get() as u64,
            observation,
            facts: source.technical.as_ref().clone(),
            session: id,
            membership,
            query,
        };
        // A drain-only decision retains Selection for fresh destination
        // admission. It never needs a second observation/facts input owner.
        let input = (!restart_after_drain).then(|| s::engine::Input {
            track: selection.track,
            observation: selection.observation.clone(),
            facts: selection.facts.clone(),
            request: s::Request {
                stamp: crate::decoder_provider::Stamp {
                    source_generation: id,
                    session: live.output_session,
                    output_epoch: live.generation,
                    device_generation: live.generation,
                    settings_revision: live.settings.revision,
                    track_segment: ticket,
                    handoff_ticket: ticket,
                    decode_generation: id,
                    membership_revision: membership,
                    query_revision: query,
                },
                settings: live.settings,
                target: None,
                gain,
                muted: false,
            },
        });
        let boundary = live.port.boundary_handle();
        let continuation = match input {
            Some(input) if boundary.enabled() => {
                let (serial, policy) = authorization.ok_or(DeviceControlError::InvalidSource)?;
                if boundary.gate.snapshot().authorization() != serial {
                    return Err(DeviceControlError::InvalidSource);
                }
                live.port.prepare_successor(input, serial, policy)
            }
            input => live.port.continue_with(input),
        };
        let receipt = continuation.map_err(DeviceControlError::SuccessorQueue)?;
        live.successor = Some(selection);
        live.successor_ticket = Some(ticket);
        live.logical_exhaustion = None;
        live.restart_after_drain = restart_after_drain;
        live.next_ticket = following_ticket;
        live.decision_sent = true;
        let receipt = SuccessorReceipt {
            output_generation: generation,
            source_session: Some(id),
            ticket: Some(ticket),
            notification_error: receipt.notification_error,
        };
        if receipt.notification_error.is_some() {
            state.successor_notification_failure.get_or_insert(receipt);
        }
        state.successor_receipt = Some(receipt);
        Ok(Some(id))
    }
    pub fn play_source(
        &mut self,
        source: &LibrarySource,
        _format: DecoderFormat,
        membership: u64,
        query: u64,
    ) -> Result<u64, DeviceControlError> {
        use std::os::windows::ffi::OsStrExt;
        let mut state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        state.poll();
        state.admit()?;
        let session = next()?;
        let observation = crate::import_source::IdentifiedSource {
            path: source.path.clone(),
            path_bytes: source
                .path
                .as_os_str()
                .encode_wide()
                .flat_map(u16::to_le_bytes)
                .collect(),
            path_key: source.path_key.clone(),
            size: source.file_bytes,
            mtime_ns: source.modified_ns,
        };
        if !source.technical.matches(&observation) {
            return Err(DeviceControlError::InvalidSource);
        }
        // A fresh Play adopts a new playing intent, including after a paused
        // seek. The old consumed cursor remains fenced by the source session.
        state.paused = false;
        state.paused_target = None;
        state.selected = Some(Selection {
            seek_supported:None,
            track: source.anchor.id().get() as u64,
            observation,
            facts: source.technical.as_ref().clone(),
            session,
            membership,
            query,
        });
        state.snapshot.source_session = session;
        state.snapshot.source_sample_rate = source.sample_rate;
        state.snapshot.duration_frames = source.duration_frames;
        state.snapshot.played_position_frames = 0;
        state.snapshot.clock_available = false;
        state.issue(true, Target::Exact(0))
    }
    pub fn pause(&mut self) -> Result<u64, DeviceControlError> {
        let mut state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        state.poll();
        state.admit_halt()?;
        state.paused = true;
        state.paused_target = state.retained_exact_target();
        state.issue(false, Target::Consumed)
    }
    pub fn stop(&mut self) -> Result<u64, DeviceControlError> {
        let mut state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        state.poll();
        state.admit_halt()?;
        state.paused = false;
        state.paused_target = None;
        state.issue(false, Target::Exact(0))
    }
    pub fn resume(&mut self) -> Result<u64, DeviceControlError> {
        let mut state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        state.poll();
        state.admit()?;
        let target = state.resume_target()?;
        state.paused = false;
        state.paused_target = None;
        state.issue(true, target)
    }
    /// Read-only admission before Queue retires output or captures processing.
    pub(crate) fn check_resume(&self) -> Result<(), DeviceControlError> {
        let mut state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        state.poll();
        state.admit()?;
        state.resume_target().map(|_| ())
    }
    pub(crate) fn check_source_target(&self, source: &LibrarySource, frame: u64) -> Result<(), DeviceControlError> {
        self.check_source_target_qualified(source,frame,None)
    }
    pub(crate) fn check_source_target_qualified(&self,source:&LibrarySource,frame:u64,qualification:Option<&s::probe::Qualification>)->Result<(),DeviceControlError>{
        let state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        if frame == 0 {
            return Ok(());
        }
        let retained = state.selected.as_ref().filter(|selected| {
            selected.track == source.anchor.id().get() as u64
                && selected.observation.path == source.path
                && selected.observation.path_key == source.path_key
                && selected.observation.size == source.file_bytes
                && selected.observation.mtime_ns == source.modified_ns
                && selected.facts.stream.fingerprint().ok().zip(source.technical.stream.fingerprint().ok()).is_some_and(|(a,b)| a == b)
        });
        let supported = qualification.is_some_and(|q|state.engine.probe().accepts_seek(q,&source.technical))||retained.map_or(
            source.technical.stream.backend == crate::metadata::technical::Backend::Symphonia,
            Selection::can_seek,
        );
        if supported { Ok(()) } else { Err(DeviceControlError::SeekUnavailable) }
    }
    #[cfg(test)] // Queue authority uses exact atomic admission; legacy control fixtures retain this wrapper.
    pub(crate) fn replay(&mut self) -> Result<u64, DeviceControlError> {
        let mut state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        state.poll();
        state.admit()?;
        state.paused = false;
        state.paused_target = None;
        state.issue(true, Target::Exact(0))
    }
    pub fn seek(&mut self, frame: u64) -> Result<u64, DeviceControlError> {
        let mut state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        state.poll();
        state.admit()?;
        if !state.selected.as_ref().is_some_and(Selection::can_seek){return Err(DeviceControlError::SeekUnavailable);}
        let frame = state
            .snapshot
            .duration_frames
            .map_or(frame, |v| frame.min(v));
        let play = !state.paused;
        if !play {
            state.paused_target = Some(frame);
        }
        state.issue(play, Target::Exact(frame))
    }
    /// Same-source Queue seek after original retirement. The returned target is
    /// installed before task creation, so first Start waits for fresh original
    /// Queue/SQL/frontend boundary registration just like ordinary admission.
    pub(crate) fn resume_registered_seek(
        &mut self,
        frame: u64,
        operation: u64,
    ) -> Result<TargetStamp, DeviceControlError> {
        let mut state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        state.poll();
        state.admit()?;
        if !state.selected.as_ref().is_some_and(Selection::can_seek){return Err(DeviceControlError::SeekUnavailable);}
        if operation == 0
            || !state.require_boundary_registration
            || state.live.is_some()
            || state.pending.is_some()
            || !state.snapshot.worker_completed
            || !state.snapshot.output_stop_acknowledged
            || !state.paused
        {
            return Err(DeviceControlError::Exhausted);
        }
        let frame = state
            .snapshot
            .duration_frames
            .map_or(frame, |end| frame.min(end));
        state.paused = false;
        state.paused_target = None;
        let generation = state.issue_target(true, Target::Exact(frame), Some(operation))?;
        Ok(TargetStamp {
            operation,
            generation,
            source_session: state.snapshot.source_session,
        })
    }
    pub fn set_gain(&self, gain: f64) -> Result<(), DeviceControlError> {
        if !gain.is_finite() || !(0.0..=1.0).contains(&gain) {
            return Err(DeviceControlError::InvalidGain);
        }
        let mut state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        state.gain = gain;
        if let Some(live) = &state.live {
            live.port
                .set_gain(state.gain, false)
                .map_err(|_| DeviceControlError::InvalidGain)?;
        }
        Ok(())
    }
    /// Explicit Play/Resume capture only. Ordinary automatic B continuation does
    /// not call this seam or restart the already running output ramp.
    pub fn capture_output_intent(
        &self,
        intent: crate::eq_contract::OutputSetupIntent,
    ) -> Result<(), DeviceControlError> {
        intent
            .validate()
            .map_err(|_| DeviceControlError::InvalidGain)?;
        let mut state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        if state.closing || state.fatal {
            return Err(DeviceControlError::Closed);
        }
        if state.output_setup.is_some_and(|old| {
            old.revision > intent.revision || (old.revision == intent.revision && old != intent)
        }) {
            return Err(DeviceControlError::StaleOutputIntent);
        }
        state.output_setup = Some(intent);
        Ok(())
    }
    /// Explicit Play/Resume/replay only. The original setup owner holds first
    /// service/Start for this complete intent and any newer accepted replacement.
    pub fn capture_initial_dsp_intent(
        &self,
        intent: crate::eq_contract::ProcessingIntent,
        requires_initial_float: bool,
    ) -> Result<(), DeviceControlError> {
        let mut state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        if state.closing || state.fatal {
            return Err(DeviceControlError::Closed);
        }
        let setup = s::InitialProcessingSetup::new(intent, requires_initial_float)
            .map_err(|_| DeviceControlError::StaleDspIntent)?;
        if state.initial_dsp_setup.is_some_and(|old| {
            old.intent().stamp().revision > intent.stamp().revision
                || (old.intent().stamp().revision == intent.stamp().revision && old != setup)
        }) {
            return Err(DeviceControlError::StaleDspIntent);
        }
        state.initial_dsp_setup = Some(setup);
        Ok(())
    }
    /// Explicit neutral capture only. A rejected setup can leave untransferred
    /// captures staged here; retire them before ordinary transport takes over.
    /// This never alters the running owner or releases its retirement fences.
    pub(crate) fn capture_passthrough_intent(
        &self,
        neutral: crate::eq_contract::PassthroughIntent,
    ) -> Result<(), DeviceControlError> {
        let intent = neutral.stamp();
        let mut state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        if state.closing || state.fatal {
            return Err(DeviceControlError::Closed);
        }
        if state.initial_dsp_setup.is_some_and(|old| {
            old.intent().stamp().revision > intent.revision
                || (old.intent().stamp().revision == intent.revision
                    && (old.intent().stamp() != intent
                        || old.intent().bypassed()
                        || old.requires_initial_float()))
        }) {
            return Err(DeviceControlError::StaleDspIntent);
        }
        state.initial_dsp_setup = None;
        state.output_setup = None;
        Ok(())
    }
    pub fn applied_revision(&self) -> Option<(u64, u64)> {
        let mut state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        state.poll();
        state.applied
    }
    pub fn description(&self) -> Arc<str> {
        self.state
            .lock()
            .unwrap_or_else(|v| v.into_inner())
            .description
            .clone()
    }
    pub fn failure_detail(&self) -> Option<Arc<str>> {
        self.state
            .lock()
            .unwrap_or_else(|v| v.into_inner())
            .failure_detail
            .clone()
    }
    pub fn terminal_failure(&self) -> Option<TerminalFailure> {
        self.state
            .lock()
            .unwrap_or_else(|v| v.into_inner())
            .terminal_failure
            .clone()
    }
    /// Read the original live task under the existing control-side lock. This
    /// deliberately does not call State::poll or consume Ready/retirement/events.
    #[cfg(test)]
    pub(crate) fn startup_diagnostic(&self) -> Option<StartupDiagnostic> {
        let state = self.state.lock().ok()?;
        Some(StartupDiagnostic {
            snapshot_generation: state.snapshot.generation,
            pending: state.pending.is_some(),
            live_generation: state.live.as_ref().map(|live| live.generation),
            current_ready: state.live.as_ref().is_some_and(|live| live.ready.is_some()),
            target_desired: state.target.map(|(_, _, desired)| desired),
            task: state
                .live
                .as_ref()
                .map(|live| live.port.startup_diagnostic()),
        })
    }
    pub fn snapshot(&self) -> DeviceSnapshot {
        let mut state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        state.poll();
        state.snapshot.clone()
    }
    /// One owner observation for identity, cursor, qualification and applied
    /// settings. Separate polling getters must not split one UI publication.
    pub fn presentation(&self) -> (DeviceSnapshot, Arc<str>, Option<(u64, u64)>) {
        let mut state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        state.poll();
        (
            state.snapshot.clone(),
            state.description.clone(),
            state.applied,
        )
    }
    /// Authenticate an accepted logical paused position against the already
    /// reconciled observation. Do not poll here: a second consumption observation
    /// must not change the source paired with the application's Queue cursor.
    /// This proves an original control origin, never decoded/consumed progress.
    pub(crate) fn settled_checkpoint_origin(
        &self,
        snapshot: &DeviceSnapshot,
    ) -> Option<ControlOrigin> {
        let state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        let origin = state.control_origin?;
        (origin.kind == ControlOriginKind::RequestedPosition
            && origin.generation == snapshot.generation
            && origin.source_session == snapshot.source_session
            && snapshot.requested_position_frames == Some(origin.frame)
            && state.snapshot.requested_position_frames == snapshot.requested_position_frames
            && state.snapshot.generation == snapshot.generation
            && state.snapshot.source_session == snapshot.source_session
            && state
                .selected
                .as_ref()
                .is_some_and(|s| s.session == snapshot.source_session)
            && snapshot.state == DeviceState::Paused
            && state.snapshot.state == DeviceState::Paused
            && snapshot.output_stop_acknowledged
            && snapshot.worker_completed
            && snapshot.preparation.is_none()
            && snapshot.failure.is_none()
            && snapshot.teardown_failure.is_none()
            && state.live.is_none()
            && state.pending.is_none()
            && state.retiring_target.is_none()
            && !state.closing
            && !state.fatal)
            .then_some(origin)
    }
    pub fn request_close(&mut self) {
        let mut state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        state.closing = true;
        state.pending = None;
        if let Some(live) = &state.live {
            let _ = live.port.request_stop();
        }
        state.snapshot.state = DeviceState::Closing;
        state.poll();
    }
    pub(crate) fn workers_finished(&self) -> bool {
        let mut state = self.state.lock().unwrap_or_else(|v| v.into_inner());
        state.poll();
        state.live.is_none() && state.pending.is_none()
    }
    pub(crate) fn join_with_snapshot(mut self) -> (DeviceSnapshot, Result<(), DeviceControlError>) {
        self.request_close();
        // This facade owns task/output retirement, not the app-lifetime decoder
        // thread. Application Close separately joins that original Engine owner.
        while !self.workers_finished() {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let snapshot = self.snapshot();
        let report = self
            .state
            .lock()
            .unwrap_or_else(|v| v.into_inner())
            .failed_retirement
            .take();
        let result = if let Some(report) = report {
            Err(DeviceControlError::Retirement(Box::new(report)))
        } else if let Some(failure) = snapshot.teardown_failure {
            Err(DeviceControlError::Teardown(failure))
        } else if snapshot.failure == Some(DeviceFailure::WorkerPanicked) {
            Err(DeviceControlError::WorkerPanicked)
        } else {
            Ok(())
        };
        (snapshot, result)
    }
}
impl<O: s::OutputFactory> Drop for DevicePlayback<O> {
    fn drop(&mut self) {
        self.request_close();
        while !self.workers_finished() {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }
}
impl<O: s::OutputFactory> State<O> {
    fn retired_resume_frame(&self) -> Option<u64> {
        let receipt = self.last_task_retirement?;
        (self.live.is_none()
            && receipt.source_session == self.snapshot.source_session
            && receipt.reusable
            && receipt.io_completed
            && receipt.output_stop_acknowledged
            && receipt.output_owner_joined)
            .then(|| receipt.consumed_frame.or(receipt.validated_frame))
            .flatten()
    }
    fn retained_exact_target(&self) -> Option<u64> {
        self.paused_target.or_else(|| {
            self.control_origin
                .filter(|origin| origin.source_session == self.snapshot.source_session)
                .map(|origin| origin.frame)
        })
    }
    fn resume_target(&self) -> Result<Target, DeviceControlError> {
        if self.selected.is_none() {
            return Err(DeviceControlError::NoSource);
        }
        // Stop owns an explicit zero even while the original task retires.
        let target = if self.reset_after_stop {
            Target::Exact(0)
        } else {
            // An accepted seek remains the logical origin until its new owner
            // validates it. Repeated controls cannot resolve it from the old
            // task's consumed cursor while halt/I/O/join are still pending.
            self.retained_exact_target()
                .or_else(|| self.retired_resume_frame())
                .map_or(Target::Consumed, Target::Exact)
        };
        self.validate_target(true, &target)?;
        Ok(target)
    }
    fn validate_target(&self, play: bool, target: &Target) -> Result<(), DeviceControlError> {
        let reconstructs = match target {
            Target::Exact(frame) => *frame != 0,
            // A live task can advance its final cursor during halt. Its current
            // zero observation cannot authorize an unsupported reconstruction.
            Target::Consumed => play && (self.live.is_some() || self.snapshot.played_position_frames != 0),
        };
        if reconstructs && !self.selected.as_ref().is_some_and(Selection::can_seek) {
            Err(DeviceControlError::SeekUnavailable)
        } else {
            Ok(())
        }
    }
    fn observe_submissions(
        snapshot: &mut DeviceSnapshot,
        value: super::typed_transport::Submissions,
    ) {
        snapshot.submitted_content_frames = value.content;
        snapshot.silent_frames = value.silence;
        snapshot.starvation_frames = value.starvation;
        snapshot.padding_frames = value.padding;
    }
    fn admit_halt(&self) -> Result<(), DeviceControlError> {
        if self.closing || self.fatal || self.engine.failed() {
            Err(DeviceControlError::Closed)
        } else {
            Ok(())
        }
    }
    fn admit(&self) -> Result<(), DeviceControlError> {
        self.admit_halt()?;
        if self.retiring_target.is_some() {
            // Pause and Stop can update the control origin during retirement.
            // Commands that can acquire output must wait for the original receipt.
            Err(DeviceControlError::SuccessorQueue(s::Fault::Transport(
                super::typed_transport::Error::Busy,
            )))
        } else {
            Ok(())
        }
    }
    fn issue(&mut self, play: bool, target: Target) -> Result<u64, DeviceControlError> {
        self.issue_target(play, target, None)
    }
    fn issue_target(
        &mut self,
        play: bool,
        target: Target,
        operation: Option<u64>,
    ) -> Result<u64, DeviceControlError> {
        self.validate_target(play, &target)?;
        self.target = None;
        self.interruption = None;
        if self.selected.is_none() {
            return Err(DeviceControlError::NoSource);
        }
        let generation = next()?;
        if let Some(operation) = operation {
            let Target::Exact(frame) = target else {
                return Err(DeviceControlError::InvalidSource);
            };
            self.target = Some((
                TargetStamp {
                    operation,
                    generation,
                    source_session: self.snapshot.source_session,
                },
                frame,
                DesiredState::Playing,
            ));
        }
        self.snapshot.generation = generation;
        self.snapshot.failure = None;
        self.failure_detail = None;
        self.reset_after_stop = !play && !self.paused && matches!(&target, Target::Exact(0));
        self.control_origin = match target {
            Target::Exact(frame) => Some(ControlOrigin {
                generation,
                source_session: self.snapshot.source_session,
                frame,
                kind: if self.reset_after_stop {
                    ControlOriginKind::Stop
                } else {
                    ControlOriginKind::RequestedPosition
                },
            }),
            Target::Consumed => self.control_origin.map(|origin| ControlOrigin {
                generation,
                ..origin
            }),
        };
        self.snapshot.requested_position_frames = match target {
            Target::Exact(v) => Some(v),
            Target::Consumed => None,
        };
        self.pending = play.then_some(Pending {
            generation,
            target,
            settings: self.settings,
        });
        if let Some(live) = &self.live {
            if self.retiring_target.is_none() {
                live.port
                    .request_stop()
                    .map_err(|_| DeviceControlError::Closed)?;
            }
            self.snapshot.state = DeviceState::StoppingIO;
        } else if play {
            self.snapshot.state = DeviceState::Opening;
        } else {
            self.snapshot.state = if self.paused {
                DeviceState::Paused
            } else {
                DeviceState::Stopped
            };
        }
        self.poll();
        Ok(generation)
    }
    fn fail(&mut self, fault: s::Fault) {
        self.fail_at(fault, self.snapshot.generation, true);
    }
    fn fail_at(&mut self, fault: s::Fault, generation: u64, current_source: bool) {
        let lost = match &fault {
            s::Fault::Transport(super::typed_transport::Error::DeviceChanged) => true,
            s::Fault::Transport(super::typed_transport::Error::Device(code)) => matches!(
                crate::platform::output_query::classify_hresult(*code),
                super::output_policy::Fault::DeviceInvalidated(_)
            ),
            s::Fault::Policy(
                super::output_policy::Error::EndpointChanged
                | super::output_policy::Error::Native(
                    super::output_policy::Fault::DeviceInvalidated(_),
                ),
            ) => true,
            _ => false,
        };
        let failure = match fault {
            s::Fault::Transport(super::typed_transport::Error::DeviceChanged) => {
                DeviceFailure::Native(NativeError::DeviceLost)
            }
            s::Fault::Transport(super::typed_transport::Error::InitialDspRejected(reason)) => {
                DeviceFailure::InitialDspRejected(reason)
            }
            s::Fault::Source(e) => DeviceFailure::Source(match e.fault {
                super::typed_transport::SourceFault::Unsupported => {
                    super::PlaybackFailure::Unsupported
                }
                super::typed_transport::SourceFault::RuntimeUnavailable => {
                    super::PlaybackFailure::NativeVersion
                }
                super::typed_transport::SourceFault::ResourceLimit
                | super::typed_transport::SourceFault::SeekLimit => super::PlaybackFailure::Limit,
                _ => super::PlaybackFailure::InvalidInput,
            }),
            s::Fault::DecoderPanicked | s::Fault::OutputPanicked | s::Fault::Disconnected => {
                DeviceFailure::WorkerPanicked
            }
            s::Fault::CompetingSessions(n) => {
                DeviceFailure::Native(NativeError::CompetingSessions(n))
            }
            s::Fault::Transport(super::typed_transport::Error::Device(code)) => {
                DeviceFailure::Native(if lost {
                    NativeError::DeviceLost
                } else {
                    NativeError::Windows(code)
                })
            }
            s::Fault::Policy(super::output_policy::Error::NoSupportedCandidate { .. }) => {
                DeviceFailure::Native(NativeError::UnsupportedFormat)
            }
            s::Fault::Transport(super::typed_transport::Error::Source(primary)
                | super::typed_transport::Error::SourceCleanup { primary, .. }) => DeviceFailure::Source(match primary {
                super::typed_transport::SourceFault::Unsupported => super::PlaybackFailure::Unsupported,
                super::typed_transport::SourceFault::RuntimeUnavailable => super::PlaybackFailure::NativeVersion,
                super::typed_transport::SourceFault::ResourceLimit | super::typed_transport::SourceFault::SeekLimit => super::PlaybackFailure::Limit,
                _ => super::PlaybackFailure::InvalidInput,
            }),
            _ => DeviceFailure::Transport,
        };
        self.terminal_failure = Some(TerminalFailure {
            generation,
            failure,
            detail: self.failure_detail.clone(),
            completed_tuple_change: None,
        });
        if !current_source {
            return;
        }
        self.snapshot.failure = Some(failure);
        self.snapshot.state = if lost {
            self.paused = true;
            DeviceState::DeviceLost
        } else {
            DeviceState::Error
        };
    }
    fn poll(&mut self) {
        // All of these callbacks are control-owner work. Source retirement is
        // delivered only after actual provider unregister/admission completion.
        let hook_fault = if let Some(live) = &mut self.live {
            let mut result =
                live.poll_ready(&mut self.snapshot, &self.endpoint,&mut self.selected, &mut self.eq_hooks);
            if let Some(discard) = live.discard {
                if live.port.boundary_handle().discarded(discard.ticket.source) {
                    self.discard_completed = Some(discard.ticket);
                    live.successor = None;
                    live.successor_ticket = None;
                    live.successor_ready = None;
                    live.discard = None;
                    // Root still owns B's projection/pin until explicit ACK.
                    live.decision_sent = true;
                }
            }
            for _ in 0..2 {
                let Some(identity) = live.port.take_source_retired() else {
                    break;
                };
                if result.is_ok() {
                    result = self.eq_hooks.source_retired(identity);
                }
            }
            result.err().map(|error| {
                let _ = live.port.request_stop();
                (error, live.generation)
            })
        } else {
            None
        };
        if let Some((error, generation)) = hook_fault {
            self.eq_hooks.error = Some(error);
            self.fatal = true;
            self.pending = None;
            self.fail_at(
                s::Fault::Transport(super::typed_transport::Error::Capacity),
                generation,
                true,
            );
        }
        let ready_notification = self.live.as_mut().and_then(|live| {
            let error = live.port.ready_notification_error()?;
            if live.notification_error.is_some() {
                return None;
            }
            live.notification_error = Some(error);
            let cancellation = live.port.request_stop().err();
            live.cancellation_notification_error = cancellation;
            Some((live.generation, error, cancellation))
        });
        if let Some((generation, error, cancellation)) = ready_notification {
            self.failure_detail = Some(format!(
                "Readiness capacity notification: {error:?}; cancellation notification: {cancellation:?}"
            ).into());
            self.fail_at(s::Fault::Transport(error), generation, true);
        }
        if let Some(live) = &mut self.live {
            if live.port.target_validated()
                && self
                    .control_origin
                    .is_some_and(|origin| origin.generation == live.generation)
            {
                self.control_origin = None;
            }
            if let Some((stamp, frame, desired)) = self.target
                && stamp.generation == live.generation
                && self.snapshot.generation == stamp.generation
                && desired != DesiredState::Playing
                && live.port.target_ready()
                && live.notification_error.is_none()
                && !self.fatal
            {
                self.snapshot.state = if desired == DesiredState::Paused {
                    DeviceState::Paused
                } else {
                    DeviceState::Stopped
                };
                self.snapshot.position_frames = frame;
                self.snapshot.requested_position_frames = None;
            }
            if live.port.applied() {
                self.applied = Some((live.generation, live.settings.revision));
                if let Some(description) = &live.description {
                    self.description = description.clone();
                }
                if self.pending.is_none()
                    && self.snapshot.generation == live.generation
                    && live.notification_error.is_none()
                    && !self.fatal
                {
                    self.snapshot.state = DeviceState::Playing;
                    if self.snapshot.requested_position_frames.is_some() {
                        self.snapshot.position_frames = live.start_frame;
                    }
                    self.snapshot.requested_position_frames = None;
                }
            }
            let cursor = live.port.cursor();
            Self::observe_submissions(&mut self.snapshot, live.port.submissions());
            if let Some((predecessor, identity)) = live.observe_cursor(
                cursor,
                &mut self.snapshot,
                &mut self.selected,
                &mut self.description,
            ) && let Err(error) = self.eq_hooks.promoted(predecessor, identity)
            {
                self.eq_hooks.error = Some(error);
            }
            match live.port.poll_retirement() {
                Ok(None) => return,
                Err(fault) => {
                    if let Some(stamp) = self.retiring_target.take() {
                        self.target_retirement = Some(TargetRetirement {
                            stamp,
                            retired_generation: live.generation,
                            source_session: live.selection.session,
                            consumed_identity: None,
                            consumed_frame: None,
                            validated_frame: None,
                            control_origin: self.control_origin,
                            output_stop_acknowledged: false,
                            io_completed: false,
                            output_owner_joined: false,
                            reusable: false,
                            notification_error: live
                                .notification_error
                                .or(live.cancellation_notification_error),
                        });
                    }
                    if let Some(epoch) = std::num::NonZeroU64::new(live.generation) {
                        let result = self
                            .eq_hooks
                            .output_retired(EqOutputRetired::unconfirmed(epoch));
                        if let Err(error) = result {
                            self.eq_hooks.error = Some(error);
                        }
                    }
                    self.live = None;
                    self.fatal = true;
                    self.pending = None;
                    self.fail(fault);
                    return;
                }
                Ok(Some(report)) => {
                    // Cumulative receipt replaces telemetry; it is never added
                    // again, even if the final cursor publication was dropped.
                    Self::observe_submissions(&mut self.snapshot, report.submissions);
                    if live.notification_error.is_some()
                        || report.decoder.as_ref().is_some_and(|f| !canceled(f))
                        || report.output.as_ref().is_some_and(|f| {
                            !canceled(&f.primary) || f.cleanup.is_some() || f.close.is_some()
                        })
                        || report.source_cleanup.is_some()
                    {
                        self.failure_detail = Some(
                            format!("Initial notification: {:?}; cancellation notification: {:?}; {report:?}", live.notification_error, live.cancellation_notification_error)
                                .chars()
                                .take(2048)
                                .collect::<String>()
                                .into(),
                        );
                    }
                    // Final halt may cross B after the last telemetry read.
                    if let Err(error) =
                        live.poll_ready(&mut self.snapshot, &self.endpoint,&mut self.selected, &mut self.eq_hooks)
                    {
                        self.eq_hooks.error = Some(error);
                    }
                    for _ in 0..2 {
                        let Some(identity) = live.port.take_source_retired() else {
                            break;
                        };
                        if let Err(error) = self.eq_hooks.source_retired(identity) {
                            self.eq_hooks.error = Some(error);
                        }
                    }
                    if let Some((predecessor, identity)) = live.observe_cursor(
                        report.cursor,
                        &mut self.snapshot,
                        &mut self.selected,
                        &mut self.description,
                    ) && let Err(error) = self.eq_hooks.promoted(predecessor, identity)
                    {
                        self.eq_hooks.error = Some(error);
                    }
                    {
                        self.control_origin = self.control_origin.map(|origin| ControlOrigin {
                            // Current-source controls follow final consumed
                            // promotion; an explicit replacement already owns
                            // snapshot.source_session and remains fenced there.
                            source_session: self.snapshot.source_session,
                            ..origin
                        });
                        let requested = self.retiring_target.take();
                        let stamp = requested.unwrap_or(RetirementStamp {
                            operation: 0,
                            generation: live.generation,
                        });
                        let receipt = TargetRetirement {
                            stamp,
                            retired_generation: live.generation,
                            source_session: report
                                .cursor
                                .identity
                                .map_or(live.selection.session, |i| i.source_generation),
                            consumed_identity: report
                                .cursor
                                .identity
                                .filter(|_| report.cursor.physical_frame != 0),
                            consumed_frame: report
                                .cursor
                                .identity
                                .filter(|_| report.cursor.physical_frame != 0)
                                .map(|_| report.cursor.source_frame),
                            validated_frame: live
                                .port
                                .target_validated()
                                .then_some(live.start_frame),
                            control_origin: self.control_origin,
                            output_stop_acknowledged: report.output_ack,
                            io_completed: report.source_retired,
                            output_owner_joined: live.port.output_owner_joined(),
                            reusable: report.reusable()
                                && (live.port.output_owner_joined() || live.ready.is_none()),
                            notification_error: live
                                .notification_error
                                .or(live.cancellation_notification_error),
                        };
                        self.last_task_retirement = Some(receipt);
                        let boundary = live.port.boundary_handle();
                        #[cfg(test)]
                        {
                            self.terminal_diagnostic = Some(format!(
                                "receipt={receipt:?} cursor={:?} decoder={:?} output={:?} policy={:?} gate={:?} physical={}",
                                report.cursor,
                                report.decoder,
                                report.output,
                                boundary.observed_terminal_policy(),
                                boundary.gate.snapshot(),
                                boundary.physical_finished()
                            ));
                        }
                        let readiness_interruption = match report.decoder.as_ref() {
                            Some(s::Fault::Transport(
                                error @ (super::typed_transport::Error::HandoffNotReady
                                | super::typed_transport::Error::HandoffCapacity
                                | super::typed_transport::Error::HandoffPhaseLimit
                                | super::typed_transport::Error::IncompatibleTuple),
                            )) => Some(*error),
                            _ => None,
                        };
                        // A render or decoder turn can observe cancellation
                        // while the last verified content becomes consumed.
                        // Preserve the reports and require the actual terminal
                        // signal, frozen policy and complete cleanup below.
                        let terminal_completion_cancellation = live.port.ended()
                            && report.decoder.as_ref().is_some_and(canceled);
                        if receipt.reusable
                            && receipt.io_completed
                            && receipt.output_stop_acknowledged
                            && receipt.output_owner_joined
                            && receipt.notification_error.is_none()
                            && report.cursor.ended
                            && (report.decoder.is_none()
                                || readiness_interruption.is_some()
                                || terminal_completion_cancellation)
                            && report.output.as_ref().is_none_or(|failure| {
                                live.port.ended()
                                    && matches!(
                                        failure.primary,
                                        s::Fault::Transport(super::typed_transport::Error::Canceled)
                                    )
                                    && failure.cleanup.is_none()
                                    && failure.close.is_none()
                            })
                            && let (Some(policy), Some(identity)) = (
                                boundary.observed_terminal_policy().or_else(|| {
                                    requested.and_then(|_| boundary.observed_settings_halt_policy())
                                }),
                                receipt.consumed_identity,
                            )
                        {
                            self.terminal_boundary = Some(TerminalBoundaryReceipt {
                                policy,
                                identity,
                                retirement: receipt,
                                interruption: readiness_interruption,
                            });
                        }
                        if requested.is_some() {
                            self.target_retirement = Some(receipt);
                        }
                    }
                    if report.cursor.ended
                        && report.cursor.physical_frame == 0
                    {
                        // Seek-to-EOF/empty-source completion is validated source
                        // position, never an observation of consumed audio.
                        self.snapshot.clock_available = false;
                        self.snapshot.played_position_frames = 0;
                    }
                    if let Some(epoch) = std::num::NonZeroU64::new(live.generation) {
                        let joined = live.port.output_owner_joined();
                        let result = if !joined && report.reusable() {
                            self.eq_hooks.unopened(epoch)
                        } else {
                            self.eq_hooks
                                .output_retired(EqOutputRetired::from_retirement(
                                    epoch, &report, joined,
                                ))
                        };
                        if let Err(error) = result {
                            self.eq_hooks.error = Some(error);
                        }
                    }
                    self.snapshot.output_stop_acknowledged = report.output_released;
                    if report.output_released {
                        self.description = format!(
                            "Output released; no decoder/render plan is active.{}",
                            if live.ready.as_ref().is_some_and(|r| r.boundary_trim_unknown) {
                                TRIM_UNKNOWN
                            } else {
                                ""
                            }
                        )
                        .into();
                    }
                    self.snapshot.worker_completed = true;
                    let generation = live.generation;
                    let completed_tuple_change = self.terminal_boundary.and_then(|boundary| {
                        CompletedTupleChange::from_original_report(
                            generation,
                            boundary,
                            &report,
                            live.port.output_owner_joined(),
                            live.notification_error,
                            live.cancellation_notification_error,
                        )
                    });
                    let current_source = self.snapshot.source_session == live.selection.session;
                    let notification_error = live.notification_error;
                    if !report.reusable() {
                        let primary = report
                            .decoder
                            .as_ref()
                            .filter(|f| !canceled(f))
                            .or_else(|| {
                                report
                                    .output
                                    .as_ref()
                                    .map(|f| &f.primary)
                                    .filter(|f| !canceled(f))
                            })
                            .cloned()
                            .or_else(|| notification_error.map(s::Fault::Transport));
                        if let Some(primary) = primary {
                            self.fail_at(primary, generation, true);
                        }
                        if report
                            .decoder
                            .as_ref()
                            .is_some_and(|f| matches!(f, s::Fault::DecoderPanicked))
                            || report
                                .output
                                .as_ref()
                                .is_some_and(|f| matches!(f.primary, s::Fault::OutputPanicked))
                        {
                            self.snapshot.failure = Some(DeviceFailure::WorkerPanicked);
                        }
                        self.fatal = true;
                        self.pending = None;
                        self.snapshot.teardown_failure = Some(DeviceTeardownFailure {
                            stream_generation: generation,
                            halt_error: report
                                .output
                                .as_ref()
                                .and_then(|v| v.cleanup)
                                .map(native_error),
                            close_error: report
                                .output
                                .as_ref()
                                .and_then(|v| v.close)
                                .map(native_error),
                            clock_error: (!report.source_retired
                                || report.source_cleanup.is_some())
                            .then_some(DeviceFailure::Transport),
                        });
                        self.snapshot.state = DeviceState::Error;
                        self.failed_retirement = Some(report);
                    } else {
                        if live.restart_after_drain
                            && report.cursor.ended
                            && report.decoder.as_ref().is_none_or(canceled)
                            && report.output.is_none()
                            && live.notification_error.is_none()
                            && live.cancellation_notification_error.is_none()
                            && live.port.output_owner_joined()
                            && self.snapshot.generation == generation
                            && self.pending.is_none()
                            && !self.paused
                            && !self.closing
                        {
                            // A drained and its original owner joined. This is
                            // an intentional interrupted boundary, not a caught
                            // render failure or authority to resume stale work.
                            self.interruption =
                                Some(super::typed_transport::Error::HandoffNotReady);
                        }
                        if self.snapshot.generation == generation
                            && report.output.as_ref().is_none_or(|f| {
                                canceled(&f.primary) && f.cleanup.is_none() && f.close.is_none()
                            })
                            && let Some(s::Fault::Transport(error)) = &report.decoder
                            && matches!(
                                error,
                                super::typed_transport::Error::HandoffNotReady
                                    | super::typed_transport::Error::HandoffCapacity
                                    | super::typed_transport::Error::HandoffPhaseLimit
                                    | super::typed_transport::Error::IncompatibleTuple
                            )
                        {
                            self.interruption = Some(*error);
                        }
                        let fault = report
                            .decoder
                            .filter(|v| !canceled(v))
                            .or_else(|| report.output.map(|v| v.primary).filter(|v| !canceled(v)))
                            .or_else(|| notification_error.map(s::Fault::Transport));
                        if let Some(fault) = fault {
                            if current_source {
                                self.pending = None;
                            }
                            self.fail_at(fault, generation, current_source);
                            if let Some(failure) = self.terminal_failure.as_mut() {
                                failure.completed_tuple_change = completed_tuple_change;
                            }
                        } else if report.cursor.ended
                            && self.pending.is_none()
                            && self.snapshot.generation == generation
                        {
                            self.snapshot.state = DeviceState::Ended;
                        } else {
                            self.snapshot.state = if self.paused {
                                DeviceState::Paused
                            } else {
                                DeviceState::Stopped
                            };
                        }
                    }
                    self.live = None;
                }
            }
        }
        if self.closing {
            if !self.fatal {
                self.snapshot.state = DeviceState::Closed;
            }
            return;
        }
        if self.fatal {
            return;
        }
        if self.eq_hooks.blocks_output() {
            return;
        }
        let Some(pending) = self.pending.take() else {
            // Stop's reset is a control origin, published only after the old
            // output has acknowledged release and its original task has joined.
            if self.reset_after_stop
                && self.snapshot.state == DeviceState::Stopped
                && self.snapshot.output_stop_acknowledged
                && self.snapshot.worker_completed
            {
                self.reset_after_stop = false;
                self.snapshot.played_position_frames = 0;
                self.snapshot.position_frames = 0;
                self.snapshot.requested_position_frames = None;
                self.snapshot.clock_available = false;
            }
            self.snapshot.seek_available = self.selected.as_ref().is_some_and(Selection::can_seek);
            return;
        };
        let Some(selection) = self.selected.clone() else {
            return;
        };
        let frame = match pending.target {
            Target::Exact(v) => v,
            // A final zero-consumption clock has no content identity. Its
            // matching validated origin is usable only after every owner fence;
            // any actual final consumption still wins over that fallback.
            Target::Consumed => self.retired_resume_frame()
                .unwrap_or(self.snapshot.played_position_frames),
        };
        // Recheck the resolved final cursor before acquiring any new output.
        if frame != 0 && !selection.can_seek() {
            self.fail(s::Fault::Transport(super::typed_transport::Error::Source(
                super::typed_transport::SourceFault::Unsupported,
            )));
            return;
        }
        let (output, signals) = match (self.open)(&self.endpoint, pending.generation) {
            Ok(v) => v,
            Err(e) => {
                self.fail(e);
                return;
            }
        };
        let request = s::Request {
            stamp: crate::decoder_provider::Stamp {
                source_generation: selection.session,
                session: selection.session,
                output_epoch: pending.generation,
                device_generation: pending.generation,
                settings_revision: pending.settings.revision,
                track_segment: pending.generation,
                handoff_ticket: 0,
                decode_generation: pending.generation,
                membership_revision: selection.membership,
                query_revision: selection.query,
            },
            settings: pending.settings,
            target: (frame != 0).then_some(frame),
            gain: self.gain,
            muted: false,
        };
        let input = s::engine::Input {
            track: selection.track,
            observation: selection.observation.clone(),
            facts: selection.facts.clone(),
            request,
        };
        let output_setup = self.output_setup.take();
        let initial_dsp_setup = self.initial_dsp_setup.take();
        let started = if let Some((stamp, _, desired)) = self.target
            && stamp.generation == pending.generation
        {
            if self.require_boundary_registration {
                self.engine.admit_registered_target(
                    input,
                    output,
                    signals,
                    self.continuous,
                    output_setup,
                    initial_dsp_setup,
                    desired,
                )
            } else {
                self.engine.admit_target(
                    input,
                    output,
                    signals,
                    self.continuous,
                    output_setup,
                    initial_dsp_setup,
                    desired,
                )
            }
        } else if output_setup.is_some() || initial_dsp_setup.is_some() {
            self.engine.start_with_setup_intents(
                input,
                output,
                signals,
                self.continuous,
                output_setup,
                initial_dsp_setup,
            )
        } else if self.continuous {
            self.engine.start_continuous(input, output, signals)
        } else {
            self.engine.start(input, output, signals)
        };
        match started {
            Ok(receipt) => {
                if self.eq_hooks.enabled {
                    receipt.port.enable_source_retirement_events();
                }
                let notification_error = receipt.notification_error;
                Self::observe_submissions(&mut self.snapshot, Default::default());
                self.live = Some(Live {
                    generation: pending.generation,
                    port: receipt.port,
                    ready: None,
                    settings: pending.settings,
                    selection: selection.clone(),
                    description: None,
                    successor: None,
                    successor_ticket: None,
                    successor_ready: None,
                    decision_sent: false,
                    logical_exhaustion: None,
                    discard: None,
                    restart_after_drain: false,
                    output_session: selection.session,
                    start_frame: frame,
                    next_ticket: pending
                        .generation
                        .checked_add(1)
                        .expect("admitted epoch has cancellation/ticket space"),
                    notification_error,
                    cancellation_notification_error: None,
                });
                self.snapshot.state = DeviceState::Opening;
                self.snapshot.clock_available = false;
                self.snapshot.output_stop_acknowledged = false;
                self.snapshot.worker_completed = false;
                self.snapshot.seek_available = selection.can_seek();
                if let Some(error) = notification_error {
                    // Retain the accepted owner before reporting notification
                    // failure. Cancellation still retires on its original task.
                    let cancellation = self.live.as_ref().unwrap().port.request_stop();
                    self.live.as_mut().unwrap().cancellation_notification_error =
                        cancellation.err();
                    self.failure_detail = Some(format!(
                        "Initial notification: {error:?}; cancellation notification: {cancellation:?}"
                    ).into());
                    self.fail(s::Fault::Transport(error));
                }
            }
            Err(fault) => {
                // Queue rejection did not transfer this capture to an owner.
                self.output_setup = output_setup;
                self.initial_dsp_setup = initial_dsp_setup;
                self.fail(fault);
            }
        }
    }
}
fn native_error(error: super::typed_transport::Error) -> NativeError {
    match error {
        super::typed_transport::Error::Device(code) => NativeError::Windows(code),
        _ => NativeError::WaitFailed,
    }
}
fn canceled(fault: &s::Fault) -> bool {
    matches!(
        fault,
        s::Fault::Transport(
            super::typed_transport::Error::Canceled
                | super::typed_transport::Error::Source(
                    super::typed_transport::SourceFault::Canceled
                )
        ) | s::Fault::Policy(super::output_policy::Error::Canceled { .. })
    ) || matches!(fault,s::Fault::Source(error) if error.fault==super::typed_transport::SourceFault::Canceled)
}
