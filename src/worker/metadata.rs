//! Bounded details mailbox, separate from playback preparation and page slots.
use super::*;
use crate::metadata::text::{FieldId, Mapping, SelectedValue};
#[path = "details_budget.rs"]
pub mod budget;

impl LibraryWorker {
    /// Install the application's shared serial technical-probe client while
    /// import/reread/removal are idle. A job captures one immutable client.
    /// This method loads no modules and creates no decoder or worker.
    pub fn install_technical_probe(
        &self,
        probe: Arc<dyn crate::metadata::technical::Probe>,
    ) -> Result<(), Admission> {
        let terminal = self
            .control
            .terminal
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if terminal.is_some() || self.control.stopping() {
            return Err(Admission::Closed);
        }
        self.control.imports.install_probe(probe)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i64)]
pub enum AttemptStatus {
    Complete = 0,
    Partial = 1,
    Failed = 2,
    Offline = 3,
    SourceChanged = 4,
    Limit = 5,
}
impl AttemptStatus {
    pub(crate) fn from_sql(v: i64) -> Result<Self, LibraryError> {
        match v {
            0 => Ok(Self::Complete),
            1 => Ok(Self::Partial),
            2 => Ok(Self::Failed),
            3 => Ok(Self::Offline),
            4 => Ok(Self::SourceChanged),
            5 => Ok(Self::Limit),
            _ => Err(LibraryError::InvalidSchema),
        }
    }
}
#[derive(Debug)]
pub struct MetadataDetailValue {
    pub index: u32,
    pub field: FieldId,
    pub ordinal: u32,
    pub value: SelectedValue,
}
#[derive(Debug)]
pub struct FieldDetailValue {
    pub index: u32,
    pub field: crate::library_fields::FieldId,
    pub ordinal: u32,
    pub value: crate::library_fields::FieldValue,
}
#[derive(Clone, Debug)]
pub struct FieldProvenance {
    pub field: crate::library_fields::FieldId,
    pub state: crate::library_fields::snapshot::FieldState,
    pub basis: Option<crate::library_fields::snapshot::ExtractionBasis>,
    pub receipt: Option<crate::library_fields::snapshot::ReadReceipt>,
    pub pending: bool,
}
#[derive(Debug)]
pub struct MetadataDetails {
    /// Original reservation also travels through retiring UI models.
    pub admission: Option<budget::DetailsLease>,
    pub field_values: Option<Vec<FieldDetailValue>>,
    pub field_states: Vec<FieldProvenance>,
    pub mixed_provenance: bool,
    /// Current technical observation; independent of last-good field receipts.
    pub technical_observation: Option<(u64, i64)>,
    pub track: TrackId,
    pub db_generation: u64,
    pub metadata_revision: u64,
    pub snapshot_revision: Option<u64>,
    pub applied_file_bytes: Option<u64>,
    pub applied_modified_ns: Option<i64>,
    pub applied_mapping_revision: Option<u64>,
    pub adapter: Option<String>,
    pub attempted_mapping_revision: Option<u64>,
    pub attempt_status: Option<AttemptStatus>,
    pub diagnostic: Option<crate::library_fields::snapshot::NumberDiagnostic>,
    pub values: Vec<MetadataDetailValue>,
    pub next_after_value: Option<u32>,
    pub(crate) retired: bool,
}
impl MetadataDetails {
    pub fn retained_payload_bytes(&self) -> usize {
        use std::mem::size_of;
        size_of::<Self>()
            + self.diagnostic.as_ref().map_or(0, |d| d.retained_capacity_bytes())
            + self.adapter.as_ref().map_or(0, String::capacity)
            + self.field_states.capacity() * size_of::<FieldProvenance>()
            + self
                .field_states
                .iter()
                .map(|state| {
                    state.basis.as_ref().map_or(0, |basis| {
                        basis.split_delimiters.as_ref().map_or(0, |values|
                            values.capacity() * size_of::<String>() + values.iter().map(String::capacity).sum::<usize>())
                            + basis
                            .selectors
                            .iter()
                            .map(|selectors| {
                                selectors.capacity()
                                    * size_of::<crate::library_fields::NativeSelector>()
                                    + selectors
                                        .iter()
                                        .map(|s| s.retained_capacity_bytes())
                                        .sum::<usize>()
                            })
                            .sum::<usize>()
                    }) + state
                        .receipt
                        .as_ref()
                        .map_or(0, |r| r.adapter.capacity() + r.object_key.capacity())
                })
                .sum::<usize>()
            + self.field_values.as_ref().map_or(0, |values| {
                values.capacity() * size_of::<FieldDetailValue>()
                    + values.iter().map(|v| v.value.retained_capacity_bytes()).sum::<usize>()
            })
            + self.values.capacity() * size_of::<MetadataDetailValue>()
            + self
                .values
                .iter()
                .map(|v| {
                    v.value.text.capacity()
                        + v.value.selector.key().len()
                        + v.value.selector.description().map_or(0, str::len)
                        + v.value.warnings.capacity()
                            * size_of::<crate::metadata::text::ValueWarning>()
                })
                .sum::<usize>()
    }
    pub(crate) fn validate_payload(&self) -> Result<(), LibraryError> {
        if self.retained_payload_bytes() > budget::DETAILS_REPLY_BYTES {
            Err(LibraryError::InvalidSchema)
        } else {
            Ok(())
        }
    }
}
/// Persisted last explicit run. Status: 0 running, 1 complete, 2 cancelled,
/// 3 incomplete/failed, 4 interrupted at restart. No automatic resume.
#[derive(Debug)]
pub struct RefreshSummary {
    pub job_id: u64,
    pub mapping_revision: u64,
    pub adapter: String,
    pub status: u8,
    pub target: u64,
    pub processed: u64,
    pub committed: u64,
    pub errors: u64,
    pub offline: u64,
    pub stale: u64,
}
#[derive(Debug)]
pub enum DetailsResponse {
    Canonical(Option<CanonicalMetadata>),
    Page(MetadataDetails),
    Retired,
    Unavailable,
    Summary(Option<RefreshSummary>),
}
#[derive(Debug)]
pub struct CanonicalMetadata {
    pub track: TrackId,
    pub metadata_revision: u64,
    pub title: String,
    pub artist: String,
    pub information: Option<Arc<crate::library_fields::information::Information>>,
    pub information_error:Option<String>,
}
#[derive(Debug)]
pub struct MetadataDetailsResult {
    pub request_id: u64,
    pub track: Option<TrackId>,
    pub db_generation: u64,
    pub result: Result<DetailsResponse, LibraryError>,
}
pub(super) enum DetailsRequest {
    Canonical {
        track: TrackId,
        admission: crate::library_fields::information::Lease,
    },
    Track {
        admission: budget::DetailsLease,
        track: TrackId,
        after: u32,
        expected: Option<u64>,
        source:Option<Arc<crate::metadata::artwork::DisplayTarget>>,
    },
    Summary,
}
#[derive(Default)]
pub(super) struct DetailsMailbox {
    state: Mutex<DetailsState>,
    budget: budget::DetailsBudget,
    information_budget: crate::library_fields::information::Budget,
}
#[derive(Default)]
struct DetailsState {
    reserved: bool,
    request: Option<(u64, DetailsRequest)>,
    result: Option<MetadataDetailsResult>,
}
impl DetailsMailbox {
    fn submit(&self, id: u64, request: DetailsRequest) -> Result<(), Admission> {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.reserved {
            return Err(Admission::QueueFull);
        }
        s.reserved = true;
        s.request = Some((id, request));
        Ok(())
    }
    pub(super) fn take(&self) -> Option<(u64, DetailsRequest)> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .request
            .take()
    }
    pub(super) fn finish(&self, result: MetadataDetailsResult) {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).result = Some(result);
    }
    fn poll(&self, revision: u64) -> Option<MetadataDetailsResult> {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let mut r = s.result.take()?;
        s.reserved = false;
        if r.db_generation != revision {
            r.result = Ok(DetailsResponse::Retired);
            r.db_generation = revision;
        }
        Some(r)
    }
}
impl LibraryWorker {
    pub fn try_canonical_metadata(&self, track: TrackId, request_id: u64) -> Result<(), Admission> {
        self.details_request(request_id, DetailsRequest::Canonical { track, admission:self.control.details.information_budget.reserve().ok_or(Admission::QueueFull)? })
    }
    pub fn try_import_with_mapping(
        &self,
        path: &std::path::Path,
        mapping: Mapping,
    ) -> Result<u64, Admission> {
        self.try_import_kind_mapping(path, None, mapping.into())
    }
    pub fn try_import_source_with_mapping(
        &self,
        kind: SourceKind,
        path: &std::path::Path,
        mapping: Mapping,
    ) -> Result<u64, Admission> {
        self.try_import_kind_mapping(path, Some(kind), mapping.into())
    }
    pub fn try_refresh_metadata(&self, mapping: Mapping) -> Result<u64, Admission> {
        self.try_refresh_read_mapping(mapping.into())
    }
    pub(crate) fn try_refresh_read_mapping(
        &self,
        mapping: crate::import::ReadMapping,
    ) -> Result<u64, Admission> {
        self.try_refresh_read_mapping_watching(mapping, None)
    }
    pub(crate) fn try_refresh_read_mapping_watching(
        &self,
        mapping: crate::import::ReadMapping,
        watch: Option<TrackId>,
    ) -> Result<u64, Admission> {
        if mapping.revision() > i64::MAX as u64 {
            return Err(Admission::InvalidOffset);
        }
        let terminal = self
            .control
            .terminal
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if terminal.is_some() || self.control.stopping() {
            return Err(Admission::Closed);
        }
        let id = self
            .control
            .imports
            .begin_metadata(mapping.revision(), true)?;
        if let Err(error) = self
            .import_jobs
            .try_send(ImportJob::Refresh { id, mapping, watch })
        {
            self.control.imports.abandon();
            return Err(match error {
                TrySendError::Full(_) => Admission::ImportBusy,
                TrySendError::Disconnected(_) => Admission::Closed,
            });
        }
        drop(terminal);
        self.control.notify();
        Ok(id)
    }
    pub fn cancel_metadata_refresh(&self, request_id: u64) -> bool {
        let cancelled = self.control.imports.cancel_refresh(request_id);
        if cancelled {
            self.control.notify();
        }
        cancelled
    }
    pub fn metadata_refresh_progress(&self) -> ImportProgress {
        self.control.imports.refresh_progress()
    }
    pub fn try_metadata_details(
        &self,
        track: TrackId,
        after_value: u32,
        expected_metadata_revision: Option<u64>,
        request_id: u64,
    ) -> Result<(), Admission> {
        self.try_metadata_details_captured(track,after_value,expected_metadata_revision,request_id,None)
    }
    pub fn try_metadata_details_captured(&self,track:TrackId,after_value:u32,expected_metadata_revision:Option<u64>,request_id:u64,source:Option<Arc<crate::metadata::artwork::DisplayTarget>>)->Result<(),Admission> {
        if after_value>128 {return Err(Admission::InvalidOffset);}
        self.details_request(
            request_id,
            DetailsRequest::Track {
                admission: self
                    .control
                    .details
                    .budget
                    .reserve()
                    .ok_or(Admission::QueueFull)?,
                track,
                after: after_value,
                expected: expected_metadata_revision,
                source,
            },
        )
    }
    pub fn try_metadata_refresh_summary(&self, request_id: u64) -> Result<(), Admission> {
        self.details_request(request_id, DetailsRequest::Summary)
    }
    fn details_request(&self, id: u64, request: DetailsRequest) -> Result<(), Admission> {
        let terminal = self
            .control
            .terminal
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if terminal.is_some() || self.control.stopping() {
            return Err(Admission::Closed);
        }
        self.control.details.submit(id, request)?;
        drop(terminal);
        self.control.notify();
        Ok(())
    }
    pub fn poll_metadata_details(&self) -> Option<MetadataDetailsResult> {
        self.control.details.poll(self.database_generation())
    }
    pub fn metadata_details_reserved_bytes(&self) -> usize {
        self.control.details.budget.reserved_bytes()
    }
}
