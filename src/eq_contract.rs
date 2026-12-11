//! Canonical application EQ DTOs. No persistence worker, parser, DSP or device work.
//!
//! Settings and metadata owners use these types rather than defining competing
//! documents. Processing crates receive their own numerical projections and never
//! depend on this application module. Validation is not durable save or admission.

use crate::{import_source::IdentifiedSource, metadata::technical, pcm, query::TrackId};
use serde::{Deserialize, Deserializer, Serialize, de};
use std::{fmt, num::NonZeroU64, sync::Arc};

mod processing;
pub use processing::*;

pub const MAX_PROFILES: usize = 8;
pub const MAX_POINTS: usize = 32;
pub const MAX_PROFILE_NAME_BYTES: usize = 256;
pub const MAX_PROFILE_NAME_SCALARS: usize = 64;
pub const MAX_OBJECT_KEY_BYTES: usize = 128;
pub const MAX_LOUDNESS_BYTES: usize = 1024;
pub const MAX_CAPTURED_LOUDNESS: usize = 2;
/// Coordinator/writer/compiler/render aggregate requirement, not a queue implementation.
pub const MAX_OUTSTANDING_OPERATIONS: usize = 4;
pub const LOUDNESS_RECORD_VERSION: u32 = 1;

/// Presentation policy only; no storage, admission or native receipt authority.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EqNoticeKind {
    ProfilesLoaded,
    ProfilesDurable,
    NoAppliedReceipt,
    Explanation,
    WaitingForPlayback(DocumentRevision),
    ApplyRejected(DocumentRevision),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EqNotice {
    kind: EqNoticeKind,
    text: Arc<str>,
}
impl EqNotice {
    pub const WAITING_FOR_PLAYBACK_TEXT: &'static str =
        "EQ settings saved. Applies on the next explicit Play or Resume.";

    pub fn profiles_loaded(text: impl Into<Arc<str>>) -> Self {
        Self {
            kind: EqNoticeKind::ProfilesLoaded,
            text: text.into(),
        }
    }
    pub fn profiles_durable(text: impl Into<Arc<str>>) -> Self {
        Self {
            kind: EqNoticeKind::ProfilesDurable,
            text: text.into(),
        }
    }
    pub fn no_applied_receipt(text: impl Into<Arc<str>>) -> Self {
        Self {
            kind: EqNoticeKind::NoAppliedReceipt,
            text: text.into(),
        }
    }
    pub fn explanation(text: impl Into<Arc<str>>) -> Self {
        Self {
            kind: EqNoticeKind::Explanation,
            text: text.into(),
        }
    }
    pub(crate) fn waiting_for_playback(document: DocumentRevision) -> Self {
        Self {
            kind: EqNoticeKind::WaitingForPlayback(document),
            text: Self::WAITING_FOR_PLAYBACK_TEXT.into(),
        }
    }
    pub(crate) fn apply_rejected(document: DocumentRevision, text: impl Into<Arc<str>>) -> Self {
        Self { kind: EqNoticeKind::ApplyRejected(document), text: text.into() }
    }
    pub fn kind(&self) -> EqNoticeKind {
        self.kind
    }
    pub fn visible_text(&self) -> Option<&str> {
        matches!(self.kind, EqNoticeKind::Explanation | EqNoticeKind::WaitingForPlayback(_)
            | EqNoticeKind::ApplyRejected(_)).then_some(self.text.as_ref())
    }
}
impl From<Arc<str>> for EqNotice {
    fn from(text: Arc<str>) -> Self {
        Self::explanation(text)
    }
}
impl From<&str> for EqNotice {
    fn from(text: &str) -> Self {
        Self::explanation(text)
    }
}
impl From<String> for EqNotice {
    fn from(text: String) -> Self {
        Self::explanation(text)
    }
}
impl AsRef<str> for EqNotice {
    fn as_ref(&self) -> &str {
        &self.text
    }
}
impl std::ops::Deref for EqNotice {
    type Target = str;
    fn deref(&self) -> &str {
        &self.text
    }
}
impl fmt::Display for EqNotice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

/// Sticky original compiler-owner failure, independent of operation-key count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompilerOwnerFailure {
    Panicked,
    UnexpectedExit,
}
impl CompilerOwnerFailure {
    pub fn message(self) -> &'static str {
        match self {
            Self::Panicked => {
                "EQ compiler owner panicked; close and restart before new EQ preparation. Saved settings and admitted audio remain separate."
            }
            Self::UnexpectedExit => {
                "EQ compiler owner stopped unexpectedly; close and restart before new EQ preparation. Saved settings and admitted audio remain separate."
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContractError {
    Capacity,
    Empty,
    Name,
    Range,
    Identity,
    Version,
}
impl fmt::Display for ContractError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Capacity => "EQ contract capacity exceeded",
            Self::Empty => "EQ contract value is empty",
            Self::Name => "Invalid profile name",
            Self::Range => "EQ contract value is nonfinite or outside its range",
            Self::Identity => "EQ contract identity mismatch",
            Self::Version => "Unsupported EQ contract version",
        })
    }
}
impl std::error::Error for ContractError {}

macro_rules! identifier {
    ($name:ident) => {
        #[derive(
            Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
        )]
        #[serde(transparent)]
        pub struct $name(NonZeroU64);
        impl $name {
            pub fn new(value: u64) -> Result<Self, ContractError> {
                NonZeroU64::new(value)
                    .map(Self)
                    .ok_or(ContractError::Identity)
            }
            pub const fn get(self) -> u64 {
                self.0.get()
            }
        }
    };
}
identifier!(ProfileId);
identifier!(PointId);
identifier!(OperationToken);
identifier!(DocumentRevision);
identifier!(ProfileRevision);
identifier!(DspRevision);

// Runtime-only identities. Deliberately no serde or Default: these do not
// change settings/DB formats and zero is never a valid owner/job identity.
macro_rules! runtime_identifier {
    ($name:ident) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(NonZeroU64);
        impl $name {
            pub fn new(value: u64) -> Result<Self, ContractError> {
                NonZeroU64::new(value)
                    .map(Self)
                    .ok_or(ContractError::Identity)
            }
            pub const fn get(self) -> u64 {
                self.0.get()
            }
        }
    };
}
runtime_identifier!(CompileJobId);
runtime_identifier!(SourceBindingSerial);

/// A DSP-relevant durable intent, independent of its A/B preparation jobs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IntentStamp {
    pub revision: DspRevision,
    pub document: DocumentRevision,
    pub profile: ProfileId,
    pub profile_revision: ProfileRevision,
    pub target: TargetLoudness,
}

/// Complete source-independent neutral intent, constructed from canonical
/// profile semantics. It permits ordinary setup capture, never DSP Applied.
#[derive(Clone, Copy)]
pub(crate) struct PassthroughIntent(IntentStamp);
impl PassthroughIntent {
    pub(crate) fn new(intent: IntentStamp, profile: &EqProfile) -> Result<Self, ContractError> {
        if profile.is_source_independent_passthrough()
            && intent.profile == profile.id
            && intent.profile_revision == profile.revision
            && intent.target == profile.target_loudness
        {
            Ok(Self(intent))
        } else {
            Err(ContractError::Identity)
        }
    }
    pub(crate) fn stamp(self) -> IntentStamp {
        self.0
    }
}

/// Stable numerical descriptor ownership across source-binding exchanges.
/// The current source/metadata/tuple remains separately fenced by DspKey.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DescriptorOwner {
    pub token: OperationToken,
    pub intent: DspRevision,
}
impl DescriptorOwner {
    pub const fn from_key(key: &DspKey) -> Self {
        Self {
            token: key.token,
            intent: key.dsp_revision,
        }
    }
}

/// Pre-Start output capture. Zero volume_sequence is valid for the restored
/// preference before any UI gain command; publication revision stays nonzero.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OutputSetupIntent {
    pub revision: NonZeroU64,
    pub volume_sequence: u64,
    pub target: f64,
}
impl OutputSetupIntent {
    pub fn validate(self) -> Result<(), ContractError> {
        if self.target.is_finite() && (0.0..=1.0).contains(&self.target) {
            Ok(())
        } else {
            Err(ContractError::Range)
        }
    }
}

/// Length checked before each insertion, including serde sequence decoding.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct BoundedVec<T, const N: usize>(Vec<T>);
impl<T, const N: usize> Default for BoundedVec<T, N> {
    fn default() -> Self {
        Self(Vec::new())
    }
}
impl<T, const N: usize> BoundedVec<T, N> {
    pub fn new(values: Vec<T>) -> Result<Self, ContractError> {
        if values.len() > N {
            return Err(ContractError::Capacity);
        }
        Ok(Self(values))
    }
    pub fn try_push(&mut self, value: T) -> Result<(), ContractError> {
        if self.0.len() == N {
            return Err(ContractError::Capacity);
        }
        self.0.push(value);
        Ok(())
    }
    #[cfg(test)]
    pub(crate) fn retained_capacity(&self) -> usize {
        self.0.capacity()
    }
    pub fn as_slice(&self) -> &[T] {
        &self.0
    }
    pub fn into_vec(self) -> Vec<T> {
        self.0
    }
}
impl<'de, T: Deserialize<'de>, const N: usize> Deserialize<'de> for BoundedVec<T, N> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor<T, const N: usize>(std::marker::PhantomData<T>);
        impl<'de, T: Deserialize<'de>, const N: usize> de::Visitor<'de> for Visitor<T, N> {
            type Value = BoundedVec<T, N>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "a sequence with at most {N} entries")
            }
            fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut values = Vec::new();
                while let Some(value) = seq.next_element()? {
                    if values.len() == N {
                        return Err(de::Error::custom(ContractError::Capacity));
                    }
                    values.push(value);
                }
                Ok(BoundedVec(values))
            }
        }
        deserializer.deserialize_seq(Visitor(std::marker::PhantomData))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct ProfileName(String);
impl ProfileName {
    pub fn new(value: &str) -> Result<Self, ContractError> {
        let value = value.trim();
        if value.is_empty()
            || value.len() > MAX_PROFILE_NAME_BYTES
            || value.chars().count() > MAX_PROFILE_NAME_SCALARS
            || value.chars().any(char::is_control)
        {
            return Err(ContractError::Name);
        }
        Ok(Self(value.to_owned()))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
    #[cfg(test)]
    pub(crate) fn retained_capacity(&self) -> usize {
        self.0.capacity()
    }
}
impl<'de> Deserialize<'de> for ProfileName {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        let name = Self::new(&value).map_err(de::Error::custom)?;
        if name.as_str() != value {
            return Err(de::Error::custom(ContractError::Name));
        }
        Ok(name)
    }
}

macro_rules! scalar {
    ($name:ident, $minimum:expr, $maximum:expr, $exclusive_minimum:expr) => {
        #[derive(Clone, Copy, Debug, PartialEq, Serialize)]
        #[serde(transparent)]
        pub struct $name(f64);
        impl $name {
            pub fn new(value: f64) -> Result<Self, ContractError> {
                if !value.is_finite()
                    || value > $maximum
                    || value < $minimum
                    || ($exclusive_minimum && value == $minimum)
                {
                    return Err(ContractError::Range);
                }
                Ok(Self(value))
            }
            pub const fn get(self) -> f64 {
                self.0
            }
        }
        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                Self::new(f64::deserialize(deserializer)?).map_err(de::Error::custom)
            }
        }
    };
}
scalar!(FrequencyHz, 20.0, 20000.0, false);
scalar!(PointGainDb, -24.0, 24.0, false);
scalar!(QualityFactor, 0.1, 20.0, false);
scalar!(PreampDb, -24.0, 24.0, false);
scalar!(ClassicGainDb, -60.0, 60.0, false);
scalar!(SamplePeak, 0.0, 100.0, true);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplayGainMode {
    Track,
    Album,
    TrackFallbackAlbum,
    AlbumFallbackTrack,
    #[default]
    Disabled,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetLoudness {
    #[default]
    Minus18Lufs,
    Minus23Lufs,
}
impl TargetLoudness {
    pub const fn lufs(self) -> i8 {
        match self {
            Self::Minus18Lufs => -18,
            Self::Minus23Lufs => -23,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EqPoint {
    pub id: PointId,
    pub frequency_hz: FrequencyHz,
    pub gain_db: PointGainDb,
    pub q: QualityFactor,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EqProfile {
    pub id: ProfileId,
    pub revision: ProfileRevision,
    pub name: ProfileName,
    pub enabled: bool,
    pub rg_mode: ReplayGainMode,
    pub target_loudness: TargetLoudness,
    pub preamp_applied_db: PreampDb,
    pub preamp_without_db: PreampDb,
    pub suppress_boosts: bool,
    pub points: BoundedVec<EqPoint, MAX_POINTS>,
}
impl EqProfile {
    /// Source-independent identity processing. Disabled ReplayGain makes its
    /// applied preamp and target inert; the no-gain preamp still affects audio.
    /// Enabled EQ and suppression retain their qualified processing path even
    /// when a particular source or rounded plan might happen to be neutral.
    pub(crate) fn is_source_independent_passthrough(&self) -> bool {
        !self.enabled
            && self.rg_mode == ReplayGainMode::Disabled
            && self.preamp_without_db.get() == 0.0
            && !self.suppress_boosts
    }

    pub fn flat(id: ProfileId, name: ProfileName) -> Self {
        Self {
            id,
            revision: ProfileRevision::new(1).expect("nonzero literal"),
            name,
            enabled: false,
            rg_mode: ReplayGainMode::TrackFallbackAlbum,
            target_loudness: TargetLoudness::Minus18Lufs,
            preamp_applied_db: PreampDb(0.0),
            preamp_without_db: PreampDb(-10.0),
            suppress_boosts: false,
            points: BoundedVec::default(),
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EqDocument {
    pub revision: DocumentRevision,
    /// The sole schema-8 additive compatibility rule: absent means unchecked.
    /// A present value is a strict Boolean; serde still rejects duplicates.
    /// Reading this field never rewrites the original settings document.
    #[serde(default)]
    pub processing_bypassed: bool,
    pub next_profile_id: ProfileId,
    pub next_point_id: PointId,
    pub active_profile_id: ProfileId,
    pub profiles: BoundedVec<EqProfile, MAX_PROFILES>,
}
impl Default for EqDocument {
    fn default() -> Self {
        let id = ProfileId::new(1).expect("nonzero literal");
        Self {
            revision: DocumentRevision::new(1).expect("nonzero literal"),
            processing_bypassed: false,
            next_profile_id: ProfileId::new(2).expect("nonzero literal"),
            next_point_id: PointId::new(1).expect("nonzero literal"),
            active_profile_id: id,
            profiles: BoundedVec(vec![EqProfile::flat(
                id,
                ProfileName::new("Flat").expect("literal"),
            )]),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointField {
    Frequency,
    Gain,
    Q,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreampBranch {
    Applied,
    WithoutGain,
}
#[derive(Clone, Debug, PartialEq)]
pub enum ProfileAction {
    New,
    NewNamed {
        name: ProfileName,
    },
    Rename {
        profile: ProfileId,
        name: ProfileName,
    },
    Duplicate {
        profile: ProfileId,
        name: ProfileName,
    },
    Delete {
        profile: ProfileId,
    },
    Select {
        profile: ProfileId,
    },
    AddPoint {
        profile: ProfileId,
    },
    DeletePoint {
        profile: ProfileId,
        point: PointId,
    },
    SetPoint {
        profile: ProfileId,
        point: PointId,
        field: PointField,
        value: f64,
    },
    SetEqEnabled {
        profile: ProfileId,
        enabled: bool,
    },
    SetReplayGainMode {
        profile: ProfileId,
        mode: ReplayGainMode,
    },
    SetTargetLoudness {
        profile: ProfileId,
        target: TargetLoudness,
    },
    SetPreamp {
        profile: ProfileId,
        branch: PreampBranch,
        value: PreampDb,
    },
    SetSuppression {
        profile: ProfileId,
        enabled: bool,
    },
}
#[derive(Clone, Debug, PartialEq)]
pub struct ProfileOperation {
    pub token: OperationToken,
    pub base_document_revision: DocumentRevision,
    pub action: ProfileAction,
}

/// Exact existing technical stream facts, not a lossy hash or a filesystem path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceVersion {
    pub object_key: BoundedVec<u8, MAX_OBJECT_KEY_BYTES>,
    pub file_bytes: u64,
    pub modified_ns: i64,
    pub stream: technical::Stream,
}
impl SourceVersion {
    pub fn from_facts(facts: &technical::Facts) -> Result<Self, ContractError> {
        facts.validate().map_err(|_| ContractError::Identity)?;
        Ok(Self {
            object_key: BoundedVec::new(facts.object_key.clone())?,
            file_bytes: facts.file_bytes,
            modified_ns: facts.modified_ns,
            stream: facts.stream.clone(),
        })
    }
    pub fn matches_source(&self, source: &IdentifiedSource) -> bool {
        self.object_key.as_slice() == source.path_key
            && self.file_bytes == source.size
            && self.modified_ns == source.mtime_ns
    }
    pub fn matches_facts(&self, facts: &technical::Facts) -> bool {
        facts.validate().is_ok()
            && self.object_key.as_slice() == facts.object_key
            && self.file_bytes == facts.file_bytes
            && self.modified_ns == facts.modified_ns
            && self.stream == facts.stream
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoudnessReason {
    Malformed,
    Conflict,
    Duplicate,
    Limit,
    UnsupportedCarrier,
    MultiplicityLost,
    UnsupportedEncoding,
    AmbiguousStream,
    SourceChanged,
    Canceled,
    Io,
    Parser,
    HeaderAccountingUnqualified,
    PeakBasisUnknown,
}
#[derive(Clone, Debug, PartialEq)]
pub enum DomainRead<T> {
    Complete(T),
    Partial(LoudnessReason),
    Failed(LoudnessReason),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GainScope {
    Track,
    Album,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GainScheme {
    ClassicReplayGain,
    R128,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Carrier {
    VorbisComments,
    OpusTags,
    Id3v2 { major: u8 },
    Mp4ItunesFreeform,
    Ape { version: u16 },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CarrierAssociation {
    SelectedStream,
    FileContainer,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyProvenance {
    pub carrier: Carrier,
    pub association: CarrierAssociation,
    /// Count from original framing/native extraction, not a get-first result.
    pub occurrences: u16,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LoudnessKey<T> {
    Missing,
    Valid {
        value: T,
        provenance: KeyProvenance,
    },
    Invalid {
        reason: LoudnessReason,
        provenance: KeyProvenance,
    },
    Conflict {
        provenance: KeyProvenance,
    },
    Unsupported {
        reason: LoudnessReason,
        provenance: Option<KeyProvenance>,
    },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PeakBasis {
    KnownHeaderAdjusted,
    Unknown,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClassicScope {
    pub gain: LoudnessKey<ClassicGainDb>,
    pub peak: LoudnessKey<SamplePeak>,
    pub peak_basis: PeakBasis,
}
/// Grammar/duplicate admission belongs to M; all i16 values are valid Q7.8 numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct R128Gain(pub i16);
impl R128Gain {
    pub fn db(self) -> f64 {
        f64::from(self.0) / 256.0
    }
}

/// The producer must bind these digests to the exact admitted runtime and decoder
/// policy. Merely constructing this value does not certify header application.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RuntimePolicyIdentity {
    pub policy_revision: std::num::NonZeroU32,
    pub runtime_set_sha256: [u8; 32],
    pub decoder_policy_sha256: [u8; 32],
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeaderApplication {
    Unqualified,
    AppliedOnce,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeaderGainFacts {
    pub source: SourceVersion,
    pub output_gain_q78: i16,
    pub application: HeaderApplication,
    pub policy: RuntimePolicyIdentity,
}
impl HeaderGainFacts {
    pub fn qualifies(
        &self,
        source: &SourceVersion,
        policy: RuntimePolicyIdentity,
        header: i16,
    ) -> bool {
        self.application == HeaderApplication::AppliedOnce
            && self.source == *source
            && self.policy == policy
            && self.output_gain_q78 == header
    }
}
/// Canonical normalized raw data, before target/preamp/suppression. M owns its
/// one compact encoding; no serde/raw JSON persistence format is introduced here.
#[derive(Clone, Debug, PartialEq)]
pub struct LoudnessSnapshot {
    pub record_version: u32,
    pub parser_policy: std::num::NonZeroU32,
    pub source: SourceVersion,
    pub track: ClassicScope,
    pub album: ClassicScope,
    pub r128_track: LoudnessKey<R128Gain>,
    pub r128_album: LoudnessKey<R128Gain>,
    pub opus_header_q78: Option<i16>,
    pub observed_header_policy: Option<RuntimePolicyIdentity>,
}
/// Codec-neutral bounded encoded payload. This does not certify snapshot encoding
/// fits; M must qualify its full codec and reject oversize before SQL publication.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EncodedLoudness {
    bytes: [u8; MAX_LOUDNESS_BYTES],
    len: u16,
}
impl EncodedLoudness {
    pub fn from_slice(bytes: &[u8]) -> Result<Self, ContractError> {
        if bytes.is_empty() {
            return Err(ContractError::Empty);
        }
        if bytes.len() > MAX_LOUDNESS_BYTES {
            return Err(ContractError::Capacity);
        }
        let mut payload = Self {
            bytes: [0; MAX_LOUDNESS_BYTES],
            len: bytes.len() as u16,
        };
        payload.bytes[..bytes.len()].copy_from_slice(bytes);
        Ok(payload)
    }
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes[..usize::from(self.len)]
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoudnessAvailability {
    Available,
    Missing,
    Stale,
    Unsupported,
    Partial,
    Failed,
}
#[derive(Clone, Debug, PartialEq)]
pub struct CapturedLoudness {
    pub track: TrackId,
    pub source: SourceVersion,
    pub metadata_revision: Option<NonZeroU64>,
    pub availability: LoudnessAvailability,
    pub snapshot: Option<LoudnessSnapshot>,
}
impl CapturedLoudness {
    pub fn current_snapshot(&self) -> Option<&LoudnessSnapshot> {
        let snapshot = self.snapshot.as_ref()?;
        (self.availability == LoudnessAvailability::Available
            && self.metadata_revision.is_some()
            && snapshot.source == self.source
            && snapshot.record_version == LOUDNESS_RECORD_VERSION)
            .then_some(snapshot)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SelectedGain {
    pub scheme: GainScheme,
    pub scope: GainScope,
    pub provenance: KeyProvenance,
    pub raw_db: f64,
    pub target_correction_db: f64,
    pub matching_peak: Option<SamplePeak>,
}
/// Display-only metadata admission; Ready does not imply a selected gain tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GainAvailability {
    Disabled,
    MetadataUnavailable(LoudnessAvailability),
    SnapshotUnavailable,
    ParserPolicyUnsupported,
    Ready,
}
/// M resolves raw candidate choice, target and preamp; P later computes E/M/X/H/S/A.
#[derive(Clone, Debug, PartialEq)]
pub struct GainSelection {
    pub requested_mode: ReplayGainMode,
    pub availability: GainAvailability,
    pub target: TargetLoudness,
    pub selected: Option<SelectedGain>,
    pub preamp_branch: PreampBranch,
    pub preamp_db: PreampDb,
    pub requested_db: f64,
    pub diagnostics: BoundedVec<LoudnessReason, 4>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveFailure {
    Busy,
    StaleRevision,
    Invalid,
    TooLarge,
    Storage,
    WriterStopped,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveDisposition {
    Durable,
    Rejected(SaveFailure),
    Uncertain,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SaveResult {
    pub token: OperationToken,
    pub document_revision: DocumentRevision,
    pub disposition: SaveDisposition,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DspKey {
    pub token: OperationToken,
    pub document_revision: DocumentRevision,
    pub profile_id: ProfileId,
    pub profile_revision: ProfileRevision,
    pub dsp_revision: DspRevision,
    pub identity: pcm::Identity,
    pub source: SourceVersion,
    pub metadata_revision: Option<NonZeroU64>,
    pub header_policy: Option<RuntimePolicyIdentity>,
    pub rate: u32,
    pub layout: pcm::Layout,
    pub precision: pcm::Precision,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AcceptedOutputSpan {
    pub output_epoch: NonZeroU64,
    pub span: pcm::FrameSpan,
}
impl AcceptedOutputSpan {
    pub fn matches(&self, key: &DspKey) -> bool {
        self.output_epoch.get() == key.identity.output_epoch
            && self.span.frames > 0
            && self.span.end().is_ok()
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveDeferralReason {
    /// The actual live workload has no adopted source-bound qualification.
    Unqualified,
    /// The actual live workload exceeds its qualified service/resource bound.
    ResourceLimit,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeferredStartState {
    /// Pause/Resume, seek and automatic source advancement do not release this.
    AwaitingNewPlayback,
    /// Startup capture is preparation, not a native Applied acknowledgment.
    StartupPending(IntentStamp),
    StartupInterrupted(IntentStamp),
    StartupFailed {
        intent: IntentStamp,
        reason: DspReason,
    },
}
/// A durable Saved revision refused for live use. No native receipt is implied.
/// Identity-only: no extra profile, source capture, PCM or operation is retained.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeferredEqStatus {
    pub document: DocumentRevision,
    pub profile: ProfileId,
    pub profile_revision: ProfileRevision,
    pub target: TargetLoudness,
    pub reason: LiveDeferralReason,
    pub last_admitted: Option<IntentStamp>,
    pub start: DeferredStartState,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DspState {
    Pending,
    Saved,
    Prepared,
    Priming,
    Transitioning,
    Ready,
    Applied,
    Rejected,
    Superseded,
    Interrupted,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DspReason {
    /// Coefficient preparation is not qualification of active numerical DSP.
    NumericalAdmissionUnqualified,
    Busy,
    Stale,
    UnsafeCombination,
    ResourceLimit,
    HeaderAccountingUnqualified,
    CarrierUnqualified,
    PrimingUnqualified,
    OutputRetired,
    NumericalFault,
    CompilerOwnerStopped,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DspReply {
    pub key: DspKey,
    pub state: DspState,
    pub accepted_span: Option<AcceptedOutputSpan>,
    pub reason: Option<DspReason>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct AppliedProfileSnapshot {
    pub profile: EqProfile,
    pub key: DspKey,
    pub accepted_span: AcceptedOutputSpan,
}
/// Revision-specific B readiness, not permission inferred from a prior timestamp.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SuccessorDspReadiness {
    pub source: SourceVersion,
    pub identity: pcm::Identity,
    pub metadata_revision: Option<NonZeroU64>,
    pub header_policy: Option<RuntimePolicyIdentity>,
    pub running: BoundedVec<DspKey, 2>,
    pub latest_desired_revision: DspRevision,
    pub target: TargetLoudness,
    pub eq_channels: u32,
    /// P's exact immutable compatibility/scaling key, not a graph/sample hash.
    pub compatibility_revision: NonZeroU64,
}

#[cfg(test)]
#[path = "../dev/tests/eq_contract.rs"]
mod tests;
