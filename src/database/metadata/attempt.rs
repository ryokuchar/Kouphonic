//! A selected-text outcome owns its snapshot; incomplete outcomes cannot carry one.
use crate::{
    eq_contract::{DomainRead, LoudnessReason, LoudnessSnapshot},
    library_fields::{FieldReadOutcome, FieldSnapshot},
    metadata::{
        technical::Facts,
        text::{self, Snapshot},
    },
    worker::metadata::AttemptStatus,
};

/// The outcomes that preserve the last-good selected text in storage.
#[derive(Clone, Copy)]
pub(crate) enum TextFailure {
    Partial,
    Failed,
    Offline,
    SourceChanged,
    Limit,
}

enum SelectedSnapshot {
    Legacy(Snapshot),
    Fields(FieldSnapshot),
}
pub(crate) struct TextAttempt {
    /// Independent domain within this same boxed source/job commit.
    pub loudness: Option<DomainRead<LoudnessSnapshot>>,
    pub mapping: u64,
    reader_adapter: &'static str,
    // The selected outcome and snapshot change together. Inline and dynamic
    // capacities are charged by owned_bytes, including the captured registry.
    status: AttemptStatus,
    pub(crate) diagnostic: Option<Box<crate::library_fields::snapshot::NumberDiagnostic>>,
    snapshot: Option<SelectedSnapshot>,
    pub source_guard: Option<std::fs::File>,
    pub technical: Option<Facts>,
}

impl TextAttempt {
    pub(crate) fn read(outcome: text::ReadOutcome, mapping: u64) -> Self {
        match outcome {
            text::ReadOutcome::Complete { snapshot, .. } => Self {
                loudness: None,
                mapping,
                reader_adapter: text::ADAPTER_ID,
                status: AttemptStatus::Complete,
                diagnostic: None,
                snapshot: Some(SelectedSnapshot::Legacy(snapshot)),
                source_guard: None,
                technical: None,
            },
            text::ReadOutcome::Partial { .. } => Self::unavailable(mapping, TextFailure::Partial),
            text::ReadOutcome::Failed { failure, .. } => Self::unavailable(
                mapping,
                if matches!(failure, text::ReadFailure::Limit(_)) {
                    TextFailure::Limit
                } else {
                    TextFailure::Failed
                },
            ),
        }
    }
    pub(crate) fn read_fields(outcome: FieldReadOutcome, mapping: u64) -> Self {
        let mut attempt = match outcome {
            FieldReadOutcome::InvalidNumber { diagnostic, .. } => {
                let mut attempt = Self::unavailable(mapping, TextFailure::Failed);
                attempt.diagnostic = Some(diagnostic);
                attempt
            }
            FieldReadOutcome::Complete { snapshot, .. } => Self {
                loudness: None,
                mapping,
                reader_adapter: crate::library_fields::FIELD_ADAPTER_ID,
                status: AttemptStatus::Complete,
                diagnostic: None,
                snapshot: Some(SelectedSnapshot::Fields(snapshot)),
                source_guard: None,
                technical: None,
            },
            FieldReadOutcome::Partial { .. } => Self::unavailable(mapping, TextFailure::Partial),
            FieldReadOutcome::Failed { failure, .. } => Self::unavailable(
                mapping,
                if matches!(failure, text::ReadFailure::Limit(_)) {
                    TextFailure::Limit
                } else {
                    TextFailure::Failed
                },
            ),
        };
        attempt.reader_adapter = crate::library_fields::FIELD_ADAPTER_ID;
        attempt
    }

    pub(crate) fn unavailable(mapping: u64, failure: TextFailure) -> Self {
        Self {
            loudness: None,
            mapping,
            reader_adapter: text::ADAPTER_ID,
            status: failure.status(),
            diagnostic: None,
            snapshot: None,
            source_guard: None,
            technical: None,
        }
    }

    pub(crate) fn set_reader_adapter(&mut self, adapter: &'static str) {
        self.reader_adapter = adapter;
    }
    pub(crate) fn reader_adapter(&self) -> &'static str {
        self.reader_adapter
    }
    pub(crate) fn status(&self) -> AttemptStatus {
        self.status
    }

    pub(crate) fn snapshot(&self) -> Option<&Snapshot> {
        match self.snapshot.as_ref() {
            Some(SelectedSnapshot::Legacy(s)) => Some(s),
            _ => None,
        }
    }
    pub(crate) fn fields_snapshot(&self) -> Option<&FieldSnapshot> {
        match self.snapshot.as_ref() {
            Some(SelectedSnapshot::Fields(s)) => Some(s),
            _ => None,
        }
    }

    pub(crate) fn refuse(&mut self, failure: TextFailure) {
        self.status = failure.status();
        self.snapshot = None;
        self.diagnostic = None;
    }

    /// Keep technical facts and the source pin through the SQL acknowledgment.
    pub(crate) fn bound_for_commit(&mut self, row: Option<&super::ImportRow>) {
        let row_bytes = row.map_or(0, super::ImportRow::owned_bytes);
        if row_bytes + self.owned_bytes() > super::super::import::MAX_IMPORT_ROW_BYTES {
            self.refuse(TextFailure::Limit);
            if row_bytes + self.owned_bytes() > super::super::import::MAX_IMPORT_ROW_BYTES {
                self.loudness = Some(DomainRead::Failed(LoudnessReason::Limit));
            }
        }
    }

    pub(crate) fn owned_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.loudness.as_ref().map_or(0, |domain| match domain {
                DomainRead::Complete(snapshot) => snapshot.source.object_key.as_slice().len(),
                _ => 0,
            })
            + self
                .technical
                .as_ref()
                .map_or(0, |f| f.object_key.capacity())
            + self.diagnostic.as_ref().map_or(0, |d| d.retained_capacity_bytes())
            + self.snapshot().map_or(0, Snapshot::retained_capacity_bytes)
            + self
                .fields_snapshot()
                .map_or(0, FieldSnapshot::retained_capacity_bytes)
    }
}

impl TextFailure {
    fn status(self) -> AttemptStatus {
        match self {
            Self::Partial => AttemptStatus::Partial,
            Self::Failed => AttemptStatus::Failed,
            Self::Offline => AttemptStatus::Offline,
            Self::SourceChanged => AttemptStatus::SourceChanged,
            Self::Limit => AttemptStatus::Limit,
        }
    }
}
