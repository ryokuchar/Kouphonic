//! Shared processing configuration and observation DTOs.
//!
//! These checked values describe intent, identity and observations; none grants
//! source, numerical, resource, output, live, or successful-write authority.
//! Actual owner-private permits remain with P/T/R/A. Constructors are crate-only
//! so a UI/external caller cannot manufacture runtime observations. Integration
//! consumers must construct observations only after the native transaction wins.
use super::{
    CompileJobId, ContractError, DocumentRevision, DspKey, DspRevision, EqDocument, EqProfile,
    IntentStamp, OperationToken, ProfileAction, SourceBindingSerial,
};
use crate::pcm;
use std::{
    num::{NonZeroU32, NonZeroU64},
    sync::Arc,
};

/// Global document actions do not pretend to be edits to every profile.
#[derive(Clone, Debug, PartialEq)]
pub enum ProcessingDocumentAction {
    Profile(ProfileAction),
    SetBypassed(bool),
}
#[derive(Clone, Debug, PartialEq)]
pub struct ProcessingDocumentOperation {
    pub token: OperationToken,
    pub base_document_revision: DocumentRevision,
    pub action: ProcessingDocumentAction,
}

/// Immutable durable intent. Source-specific loudness stays outside this value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProcessingIntent {
    stamp: IntentStamp,
    bypassed: bool,
}
impl ProcessingIntent {
    /// Structural capture only; the coordinator still joins all actual owners.
    pub(crate) fn capture(
        document: &EqDocument,
        revision: DspRevision,
    ) -> Result<Self, ContractError> {
        document.validate().map_err(|_| ContractError::Identity)?;
        let profile = document
            .active_profile()
            .map_err(|_| ContractError::Identity)?;
        Ok(Self {
            stamp: IntentStamp {
                revision,
                document: document.revision,
                profile: profile.id,
                profile_revision: profile.revision,
                target: profile.target_loudness,
            },
            bypassed: document.processing_bypassed,
        })
    }
    pub const fn stamp(self) -> IntentStamp {
        self.stamp
    }
    pub const fn bypassed(self) -> bool {
        self.bypassed
    }
    pub fn matches_profile(self, profile: &EqProfile) -> bool {
        self.stamp.profile == profile.id
            && self.stamp.profile_revision == profile.revision
            && self.stamp.target == profile.target_loudness
    }
    /// A dry intent is still not proof of native write acceptance or ownership.
    pub fn is_source_independent_passthrough(self, profile: &EqProfile) -> bool {
        self.matches_profile(profile)
            && (self.bypassed || profile.is_source_independent_passthrough())
    }
}

macro_rules! incarnation {
    ($name:ident $(, #[$constructor:meta])?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub struct $name(NonZeroU64);
        impl $name {
            /// A nonzero identity, never a capability/qualification constructor.
            $(#[$constructor])?
            pub(crate) const fn new(value: NonZeroU64) -> Self {
                Self(value)
            }
            pub const fn get(self) -> u64 {
                self.0.get()
            }
        }
    };
}
incarnation!(RepresentationIncarnation);
incarnation!(MasterIncarnationId);
incarnation!(CutoverSerial);
incarnation!(ReservationSerial, #[allow(
    dead_code, reason = "Reserved processing status is part of the public contract"
)]);

/// Rich source/profile key retained off render. Adding bypass only to a label
/// would let source exchange or newer Saved hide a different audible intent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessingDescriptorKey {
    dsp: DspKey,
    intent: ProcessingIntent,
    representation: RepresentationIncarnation,
    source_binding: SourceBindingSerial,
}
impl ProcessingDescriptorKey {
    pub(crate) fn new(
        dsp: DspKey,
        intent: ProcessingIntent,
        representation: RepresentationIncarnation,
        source_binding: SourceBindingSerial,
    ) -> Result<Self, ContractError> {
        let stamp = intent.stamp();
        if dsp.dsp_revision != stamp.revision
            || dsp.document_revision != stamp.document
            || dsp.profile_id != stamp.profile
            || dsp.profile_revision != stamp.profile_revision
        {
            return Err(ContractError::Identity);
        }
        Ok(Self {
            dsp,
            intent,
            representation,
            source_binding,
        })
    }
    pub fn dsp(&self) -> &DspKey {
        &self.dsp
    }
    pub const fn intent(&self) -> ProcessingIntent {
        self.intent
    }
    pub const fn representation(&self) -> RepresentationIncarnation {
        self.representation
    }
    pub const fn source_binding(&self) -> SourceBindingSerial {
        self.source_binding
    }
}

/// Worker-published representation boundary. This records actual Pipeline facts;
/// ordering, publication and source ownership remain T's private proof.
#[derive(Clone, Debug)]
pub struct RepresentationCutover {
    identity: pcm::Identity,
    output_ordinal: u64,
    old_incarnation: RepresentationIncarnation,
    new_incarnation: RepresentationIncarnation,
    old_representation: pcm::Representation,
    conversion: Arc<crate::processing::ConversionFacts>,
    intent: ProcessingIntent,
    serial: CutoverSerial,
}
impl RepresentationCutover {
    pub(crate) fn from_worker(
        output_ordinal: u64,
        old_incarnation: RepresentationIncarnation,
        new_incarnation: RepresentationIncarnation,
        old_representation: pcm::Representation,
        conversion: Arc<crate::processing::ConversionFacts>,
        intent: ProcessingIntent,
        serial: CutoverSerial,
    ) -> Result<Self, ContractError> {
        if old_incarnation == new_incarnation
            || matches!(old_representation, pcm::Representation::I32 { valid_bits } if !(1..=32).contains(&valid_bits))
        {
            return Err(ContractError::Identity);
        }
        Ok(Self {
            identity: conversion.config().identity,
            output_ordinal,
            old_incarnation,
            new_incarnation,
            old_representation,
            conversion,
            intent,
            serial,
        })
    }
    pub const fn identity(&self) -> pcm::Identity {
        self.identity
    }
    pub const fn output_ordinal(&self) -> u64 {
        self.output_ordinal
    }
    pub const fn old_incarnation(&self) -> RepresentationIncarnation {
        self.old_incarnation
    }
    pub const fn new_incarnation(&self) -> RepresentationIncarnation {
        self.new_incarnation
    }
    pub const fn old_representation(&self) -> pcm::Representation {
        self.old_representation
    }
    pub fn new_representation(&self) -> pcm::Representation {
        self.conversion.representation()
    }
    pub fn conversion(&self) -> &crate::processing::ConversionFacts {
        &self.conversion
    }
    pub const fn intent(&self) -> ProcessingIntent {
        self.intent
    }
    pub const fn serial(&self) -> CutoverSerial {
        self.serial
    }
}

/// R's already rounded native scalar facts, not a numerical ramp plan.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct MasterIncarnationFacts {
    pub id: MasterIncarnationId,
    pub identity: pcm::Identity,
    pub representation: RepresentationIncarnation,
    pub source_binding: SourceBindingSerial,
    pub command_revision: NonZeroU64,
    pub precision: pcm::Precision,
    pub actual_anchor: f64,
    pub target: f64,
    pub remaining_output_frames: u32,
    pub boundary_output_ordinal: u64,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MasterIncarnation(MasterIncarnationFacts);
impl MasterIncarnation {
    pub(crate) fn from_render_facts(facts: MasterIncarnationFacts) -> Result<Self, ContractError> {
        let native = |value: f64| {
            value.is_finite()
                && (0.0..=1.0).contains(&value)
                && (facts.precision == pcm::Precision::F64 || value as f32 as f64 == value)
        };
        if !native(facts.actual_anchor) || !native(facts.target) {
            return Err(ContractError::Range);
        }
        Ok(Self(facts))
    }
    pub const fn id(self) -> MasterIncarnationId {
        self.0.id
    }
    pub const fn identity(self) -> pcm::Identity {
        self.0.identity
    }
    pub const fn representation(self) -> RepresentationIncarnation {
        self.0.representation
    }
    pub const fn source_binding(self) -> SourceBindingSerial {
        self.0.source_binding
    }
    pub const fn command_revision(self) -> NonZeroU64 {
        self.0.command_revision
    }
    pub const fn precision(self) -> pcm::Precision {
        self.0.precision
    }
    pub const fn actual_anchor(self) -> f64 {
        self.0.actual_anchor
    }
    pub const fn target(self) -> f64 {
        self.0.target
    }
    pub const fn remaining_output_frames(self) -> u32 {
        self.0.remaining_output_frames
    }
    pub const fn boundary_output_ordinal(self) -> u64 {
        self.0.boundary_output_ordinal
    }
}

/// One actual native write on one initialized owner, not one arithmetic slice.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NativeTransactionId {
    output_epoch: NonZeroU64,
    device_generation: NonZeroU64,
    sequence: NonZeroU64,
}
impl NativeTransactionId {
    pub(crate) const fn new(
        output_epoch: NonZeroU64,
        device_generation: NonZeroU64,
        sequence: NonZeroU64,
    ) -> Self {
        Self {
            output_epoch,
            device_generation,
            sequence,
        }
    }
    pub const fn output_epoch(self) -> NonZeroU64 {
        self.output_epoch
    }
    pub const fn device_generation(self) -> NonZeroU64 {
        self.device_generation
    }
    pub const fn sequence(self) -> NonZeroU64 {
        self.sequence
    }
    pub fn matches(self, identity: pcm::Identity) -> bool {
        self.output_epoch.get() == identity.output_epoch
            && self.device_generation.get() == identity.device_generation
    }
}

/// Checked extent of an assembling or accepted transaction; not a write receipt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeTransactionExtent {
    id: NativeTransactionId,
    physical: pcm::FrameSpan,
}
impl NativeTransactionExtent {
    pub(crate) fn new(
        id: NativeTransactionId,
        physical: pcm::FrameSpan,
    ) -> Result<Self, ContractError> {
        if physical.frames == 0 || physical.end().is_err() {
            return Err(ContractError::Range);
        }
        Ok(Self { id, physical })
    }
    pub const fn id(self) -> NativeTransactionId {
        self.id
    }
    pub const fn physical(self) -> pcm::FrameSpan {
        self.physical
    }
}

/// Nonempty content within a native extent. Padding has no such observation.
/// Exact rational source mapping remains on T's retained canonical region.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContentWriteSpan {
    transaction: NativeTransactionId,
    identity: pcm::Identity,
    physical: pcm::FrameSpan,
    content_output: pcm::FrameSpan,
}
impl ContentWriteSpan {
    pub(crate) fn new(
        extent: NativeTransactionExtent,
        identity: pcm::Identity,
        physical: pcm::FrameSpan,
        content_output: pcm::FrameSpan,
    ) -> Result<Self, ContractError> {
        let end = physical.end().map_err(|_| ContractError::Range)?;
        let extent_end = extent.physical.end().map_err(|_| ContractError::Range)?;
        if !extent.id.matches(identity)
            || physical.frames == 0
            || physical.frames != content_output.frames
            || physical.start < extent.physical.start
            || end > extent_end
            || content_output.end().is_err()
        {
            return Err(ContractError::Identity);
        }
        Ok(Self {
            transaction: extent.id,
            identity,
            physical,
            content_output,
        })
    }
    pub const fn transaction(self) -> NativeTransactionId {
        self.transaction
    }
    pub const fn identity(self) -> pcm::Identity {
        self.identity
    }
    pub const fn physical(self) -> pcm::FrameSpan {
        self.physical
    }
    pub const fn content_output(self) -> pcm::FrameSpan {
        self.content_output
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessingMode {
    Bypassed,
    ScalarOnly,
    Filtered,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessingSpanPhase {
    Transitioning {
        from: ProcessingMode,
        to: ProcessingMode,
    },
    SettledNewOnly(ProcessingMode),
}
impl ProcessingSpanPhase {
    pub const fn target(self) -> ProcessingMode {
        match self {
            Self::Transitioning { to, .. } => to,
            Self::SettledNewOnly(mode) => mode,
        }
    }
}

/// Report data only. R emits this after T's successful whole-transaction write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProcessingWriteObservation {
    content: ContentWriteSpan,
    intent: ProcessingIntent,
    representation: RepresentationIncarnation,
    source_binding: SourceBindingSerial,
    phase: ProcessingSpanPhase,
}
impl ProcessingWriteObservation {
    pub(crate) fn new(
        content: ContentWriteSpan,
        intent: ProcessingIntent,
        representation: RepresentationIncarnation,
        source_binding: SourceBindingSerial,
        phase: ProcessingSpanPhase,
    ) -> Result<Self, ContractError> {
        if intent.bypassed() && phase.target() != ProcessingMode::Bypassed {
            return Err(ContractError::Identity);
        }
        Ok(Self {
            content,
            intent,
            representation,
            source_binding,
            phase,
        })
    }
    pub const fn content(self) -> ContentWriteSpan {
        self.content
    }
    pub const fn intent(self) -> ProcessingIntent {
        self.intent
    }
    pub const fn representation(self) -> RepresentationIncarnation {
        self.representation
    }
    pub const fn source_binding(self) -> SourceBindingSerial {
        self.source_binding
    }
    pub const fn phase(self) -> ProcessingSpanPhase {
        self.phase
    }
}

/// Cause classification only: P owns the private validated infeasibility proof.
/// A must not choose fallback from this presentation value or an error string.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterInfeasibilityReason {
    RoundedCoefficients,
    RoundedStability,
    BoundCertificate,
    RetainedCapacity {
        required_bytes: usize,
        allowed_bytes: usize,
    },
    SustainedWork {
        policy: NonZeroU32,
        required_units: u64,
        allowed_units: u64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessingProgressKind {
    CompilerReturn,
    ReceiptCapacity,
    OwnerReturn,
    TransitionSettled,
    TransactionResolved,
    SourceReady,
    RepresentationCutover,
    PublicationCapacity,
    ExplicitResume,
    SeekReady,
}
/// Observation of a producer sequence; not a registered subscription token.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProcessingProgressWatch {
    pub kind: ProcessingProgressKind,
    pub sequence: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessingPendingReason {
    CompilerBusy,
    ReceiptCapacity,
    RetiringOwners,
    TransitionInProgress,
    SourceCoherence,
    PendingForSuccessor,
    RepresentationCutover,
    PublicationCapacity,
    PausedUntilExplicitResume,
    SeekInProgress,
}
/// Presentation of the original coordinator operation; never replay authority.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessingOperationPhase {
    WaitingForDurable,
    PendingUnsent {
        reason: ProcessingPendingReason,
        watch: ProcessingProgressWatch,
    },
    Preparing(CompileJobId),
    Reserved(ReservationSerial),
    CommittedAwaitingPublication,
    AwaitingCutover,
    AwaitingWrite,
    Applied,
    RefusedDeferred,
    SupersededRetiring,
    Interrupted,
    Unknown,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProcessingOperationObservation {
    pub token: OperationToken,
    pub document: DocumentRevision,
    pub phase: ProcessingOperationPhase,
}

/// Storage evidence kind, separate from parsed compatibility and local sync.
/// S retains actual bounded bytes and the original request in the sole writer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsByteEvidence {
    DurableCandidateObserved,
    DurableUnchangedOriginal,
    PreviousObserved,
    UncertainExternalDocument,
    UncertainReadFailure,
}
