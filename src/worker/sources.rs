//! Separate one-slot source-maintenance mailbox; source UI never holds pages.
use super::*;

pub const MAX_SOURCE_ROWS: usize = 32;
pub const MAX_SOURCE_PATH_SCALARS: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i64)]
pub enum SourceKind {
    Folder = 0,
    File = 1,
}

/// Persisted last scan outcome, not a live filesystem availability probe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceStatus {
    Offline,
    Pending,
    Ready,
    Incomplete,
    Cancelled,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceId(i64);
impl SourceId {
    pub fn new(value: i64) -> Result<Self, LibraryError> {
        if value > 0 {
            Ok(Self(value))
        } else {
            Err(LibraryError::InvalidSource)
        }
    }
    pub fn get(self) -> i64 {
        self.0
    }
}

#[derive(Debug)]
pub struct RegisteredSource {
    pub id: SourceId,
    pub kind: SourceKind,
    /// Display projection only. Removal always uses id, never this text.
    pub path: String,
    pub path_truncated: bool,
    pub status: SourceStatus,
    pub track_count: u64,
}

#[derive(Debug)]
pub struct SourcePage {
    pub db_generation: u64,
    pub after_id: i64,
    pub next_after_id: Option<i64>,
    pub sources: Vec<RegisteredSource>,
}

#[derive(Debug)]
pub struct SourceRemoval {
    pub id: SourceId,
    pub existed: bool,
    pub db_generation: u64,
    pub deleted_tracks: u64,
    /// True only if the optional captured playback identity still has membership.
    /// The application must stop/clear it otherwise, and retire pending intent.
    pub watched_track_available: bool,
}

/// Read-only membership observation for an independently captured highlight.
#[derive(Debug)]
pub struct SourceMembership {
    pub track: TrackId,
    pub db_generation: u64,
    pub available: bool,
}

#[derive(Debug)]
pub enum SourceResponse {
    Page(SourcePage),
    Catalog(
        crate::source_viewport::Catalog,
        Option<crate::source_viewport::Cursor>,
        u64,
    ),
    Window(SourceWindow),
    Removed(SourceRemoval),
    Membership(SourceMembership),
}

#[derive(Debug)]
pub struct SourceWindow {
    pub data_revision: u64,
    pub request: crate::source_viewport::Request,
    pub first: usize,
    pub rows: Vec<crate::source_viewport::SourceDisplay>,
}

#[derive(Debug)]
pub struct SourceResult {
    pub request_id: u64,
    pub result: Result<SourceResponse, LibraryError>,
}

pub(super) enum SourceRequest {
    Membership(TrackId),
    Catalog(Option<i64>),
    Window(crate::source_viewport::Request),
    List {
        after_id: i64,
    },
    Remove {
        id: SourceId,
        watched: Option<TrackId>,
        catalog: Option<crate::source_viewport::Catalog>,
    },
}
#[derive(Default)]
pub(super) struct SourceMailbox {
    state: Mutex<SourceState>,
    data: Mutex<Option<Arc<AtomicU64>>>,
}
#[derive(Default)]
struct SourceState {
    reserved: bool,
    request: Option<(u64, SourceRequest)>,
    result: Option<SourceResult>,
}
impl SourceMailbox {
    pub(super) fn bind_data(&self, data: Arc<AtomicU64>) {
        *self.data.lock().unwrap_or_else(|e| e.into_inner()) = Some(data);
    }
    fn submit(
        &self,
        id: u64,
        request: SourceRequest,
        imports: &ImportControl,
    ) -> Result<(), Admission> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let maintenance = matches!(request, SourceRequest::Remove { .. });
        // ImportBusy has priority for every removal while an import owns the
        // shared gate, including when a source-list result also occupies its slot.
        if maintenance {
            imports.maintenance_begin()?;
        }
        if state.reserved {
            if maintenance {
                imports.abandon();
            }
            return Err(Admission::QueueFull);
        }
        state.reserved = true;
        state.request = Some((id, request));
        Ok(())
    }
    pub(super) fn take(&self) -> Option<(u64, SourceRequest)> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .request
            .take()
    }
    pub(super) fn finish(&self, result: SourceResult) {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).result = Some(result);
    }
    fn poll(&self) -> Option<SourceResult> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let result = state.result.take()?;
        state.reserved = false;
        Some(result)
    }
}

impl LibraryWorker {
    pub(crate) fn try_source_membership(&self, track: TrackId, request: u64) -> Result<(), Admission> {
        self.source_request(request, SourceRequest::Membership(track))
    }
    pub fn source_data_revision(&self) -> u64 {
        self.control
            .sources
            .data
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map_or(0, |data| data.load(Ordering::Acquire))
    }
    pub fn try_source_catalog(
        &self,
        request_id: u64,
        anchor: Option<i64>,
    ) -> Result<(), Admission> {
        self.source_request(request_id, SourceRequest::Catalog(anchor))
    }
    pub fn try_source_window(
        &self,
        request: crate::source_viewport::Request,
        request_id: u64,
    ) -> Result<(), Admission> {
        self.source_request(request_id, SourceRequest::Window(request))
    }
    /// Bounded keyset paging. One source request/result can be retained at once.
    pub fn try_list_sources(&self, after_id: i64, request_id: u64) -> Result<(), Admission> {
        if after_id < 0 {
            return Err(Admission::InvalidOffset);
        }
        self.source_request(request_id, SourceRequest::List { after_id })
    }
    /// Busy covers the entire admitted scan, including queued work and cancelled
    /// work whose client has not retired. This never cancels an import.
    pub fn try_remove_source(
        &self,
        id: SourceId,
        watched: Option<TrackId>,
        request_id: u64,
    ) -> Result<(), Admission> {
        self.try_remove_source_captured(id, watched, request_id, None)
    }
    pub fn try_remove_source_captured(
        &self,
        id: SourceId,
        watched: Option<TrackId>,
        request_id: u64,
        catalog: Option<crate::source_viewport::Catalog>,
    ) -> Result<(), Admission> {
        self.source_request(
            request_id,
            SourceRequest::Remove {
                id,
                watched,
                catalog,
            },
        )
    }
    fn source_request(&self, id: u64, request: SourceRequest) -> Result<(), Admission> {
        let terminal = self
            .control
            .terminal
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if terminal.is_some() || self.control.stopping() {
            return Err(Admission::Closed);
        }
        self.control
            .sources
            .submit(id, request, &self.control.imports)?;
        drop(terminal);
        self.control.notify();
        Ok(())
    }
    pub fn poll_source_result(&self) -> Option<SourceResult> {
        self.control.sources.poll()
    }
}
