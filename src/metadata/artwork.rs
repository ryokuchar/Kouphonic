//! Standalone, synchronous artwork owner. Call off the UI/SQL/render threads.
//! This is an extraction/cache core, not a scheduler or a publication authority.
mod carriers;
mod decode;
pub mod disk_cache;
pub mod background;
mod jpeg_entropy;
mod jpeg_progressive;
mod jpeg_scan;

use crate::{import_source::IdentifiedSource, metadata::MetadataError};
use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

pub const MAX_ENCODED_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_SOURCE_PIXELS: u64 = 4_000_000;
pub const MAX_DIMENSION: u32 = 4096;
pub const MAX_THUMBNAIL_EDGE: u32 = 256;
pub const MAX_CARD_EDGE: u32 = 1024;
pub const JOB_BYTES: usize = 48 * 1024 * 1024;
pub const RETAINED_BYTES: usize = 8 * 1024 * 1024;
/// Decoder/thumbnail admission identity, shared with every renderer pool key.
pub const ARTWORK_FORMAT_POLICY: u8 = 6;
/// Source provenance for the existing committed title/source publication.
/// This is display identity, not a playback or selection credential.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DisplayTarget {
    pub track: crate::query::TrackId,
    pub source: SourceObservation,
    pub database: u64,
    pub incarnation: u64,
}
/// Read-only currency handle for the final SQL/UI publication fences. Only the
/// original library request owner advances it; snapshots can lag that owner.
#[derive(Clone, Debug, Default)]
pub struct Generation(Arc<AtomicU64>);
impl Generation {
    pub fn current(&self) -> u64 {
        self.0.load(Ordering::Acquire)
    }
    pub(crate) fn advance(&self) {
        self.0
            .try_update(Ordering::AcqRel, Ordering::Acquire, |v| v.checked_add(1))
            .expect("Artwork invalidation generation exhausted");
    }
}
const MAX_CACHE_ENTRIES: usize = 128;
const OWNER_CHARGE: usize = 512;

/// Full source observation, independent of row position or pathname spelling.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceObservation {
    pub object_key: Vec<u8>,
    pub size: u64,
    pub mtime_ns: i64,
}
impl SourceObservation {
    pub fn from_source(source: &IdentifiedSource) -> Self {
        Self {
            object_key: source.path_key.clone(),
            size: source.size,
            mtime_ns: source.mtime_ns,
        }
    }
    pub(crate) fn matches(&self, source: &IdentifiedSource) -> bool {
        self.object_key == source.path_key
            && self.size == source.size
            && self.mtime_ns == source.mtime_ns
    }
}

/// The bridge must compare every field again immediately before publication.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DemandStamp {
    pub track_id: crate::query::TrackId,
    pub library_revision: u64,
    pub content_revision: u64,
    pub table_scope: u64,
    pub demand_epoch: u64,
}
pub struct Request {
    pub stamp: DemandStamp,
    pub source: IdentifiedSource,
    pub edge: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Terminal {
    Absent,
    Unsupported,
    Malformed,
    OverBudget,
    Unavailable,
}
#[derive(Clone, Debug)]
pub enum Outcome {
    Image(Arc<Thumbnail>),
    Terminal(Terminal),
}
#[derive(Debug)]
pub struct Thumbnail {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    _reservation: Reservation,
}
impl Thumbnail {
    pub fn width(&self) -> u32 {
        self.width
    }
    pub fn height(&self) -> u32 {
        self.height
    }
    /// Straight-alpha RGBA8, ordinary encoded sample values; no ICC transform.
    pub fn rgba(&self) -> &[u8] {
        &self.rgba
    }
    /// Charge any independent UI/renderer copy BEFORE allocating it. Keep this
    /// lease through its actual retirement; sharing this Arc needs no pixel copy.
    pub fn reserve_copy(&self) -> Option<CopyReservation> {
        self.reserve_representation(self.rgba.len())
    }
    /// Charge a differently sized UI/backend representation (including padding
    /// or backing storage). A bridge must retain the lease until that owner is
    /// actually retired, and separately charge every concurrent representation.
    pub fn reserve_representation(&self, bytes: usize) -> Option<CopyReservation> {
        Reservation::new(
            &self._reservation.budget,
            bytes.checked_add(OWNER_CHARGE)?,
            false,
        )
        .map(CopyReservation)
    }
}
#[derive(Debug)]
pub struct CopyReservation(#[allow(dead_code)] Reservation);
#[derive(Debug)]
pub struct ResultImage {
    pub stamp: DemandStamp,
    observation: Arc<Observed>,
    pub outcome: Outcome,
    edge: u32,
}
/// Provenance for an already admitted UI representation. No decoded pixels or
/// pathname are retained. Only the original Core can issue these identities.
#[derive(Clone, Debug)]
pub struct ReuseTicket(Arc<ReuseIdentity>);
#[derive(Debug)]
struct ReuseIdentity {
    observation: Arc<Observed>,
    library: u64,
    content: u64,
    edge: u32,
    width: u32,
    height: u32,
    policy: u8,
    serial: u64,
    generation: u64,
    _lease: Reservation,
}
pub struct ReusePin {
    pub stamp: DemandStamp,
    pub ticket: ReuseTicket,
    _pin: PublicationPin,
}
impl ReuseTicket {
    pub fn generation(&self) -> u64 {
        self.0.generation
    }
    pub fn id(&self) -> u64 {
        self.0.serial
    }
    pub fn observation(&self) -> &SourceObservation {
        &self.0.observation.source
    }
    pub fn edge(&self) -> u32 {
        self.0.edge
    }
    pub fn dimensions(&self) -> (u32, u32) {
        (self.0.width, self.0.height)
    }
    pub fn incarnations(&self) -> (u64, u64) {
        (self.0.library, self.0.content)
    }
    pub fn matches_source(&self, source: &IdentifiedSource) -> bool {
        self.0.observation.source.matches(source)
    }
}
pub fn reuse_ticket_charge() -> usize {
    OWNER_CHARGE
        + std::mem::size_of::<ReuseIdentity>()
        + 2 * std::mem::size_of::<usize>()
        + std::mem::align_of::<ReuseIdentity>()
}
/// Keep through the eventual UI publication decision, then drop. This read-only
/// verified source handle prevents replacement/writes across that decision.
pub struct PublicationPin {
    _file: std::fs::File,
}
/// A completed disk check holds the source pin independently of UI admission.
pub struct DiskCheck {
    pub(crate) observation: SourceObservation,
    pub(crate) stamp: DemandStamp,
    pub(crate) generation: u64,
    _pin: std::fs::File,
}
impl ResultImage {
    pub fn observation(&self) -> &SourceObservation {
        &self.observation.source
    }
    /// Source checks here are observation comparisons. The SQL/bridge owner
    /// supplies a freshly resolved live membership/source, never the old request.
    pub fn is_current(&self, stamp: DemandStamp, source: &IdentifiedSource) -> bool {
        self.stamp == stamp && self.observation.source.matches(source)
    }
    /// Run on the artwork worker after SQL resolves live membership/revisions.
    /// A result (including a cache hit) is NOT publication permission by itself.
    /// Retain this pin until UI compares the current stamp again and commits or
    /// discards the result. No file operation is needed in that UI callback.
    pub fn pin_current(
        &self,
        stamp: DemandStamp,
        source: &IdentifiedSource,
        cancel: &AtomicBool,
    ) -> Result<PublicationPin, LoadError> {
        canceled(cancel)?;
        if !self.is_current(stamp, source) {
            return Err(LoadError::Stale);
        }
        let file = crate::import_source::open_verified(source)
            .map_err(|_| LoadError::SourceUnavailable)?;
        canceled(cancel)?;
        Ok(PublicationPin { _file: file })
    }
}
#[derive(Debug)]
struct Observed {
    source: SourceObservation,
    _reservation: Reservation,
}
#[derive(Debug, Default)]
struct Accounting {
    jobs: usize,
    retained: usize,
    high_jobs: usize,
    high_retained: usize,
}
/// A refused card-backed representation can wait for real retained headroom.
pub struct PresentationCapacity {
    budget: Arc<Mutex<Accounting>>,
    bytes: usize,
}
impl PresentationCapacity {
    pub fn available(&self) -> bool {
        self.budget.lock().unwrap().retained.checked_add(self.bytes)
            .is_some_and(|total| total <= RETAINED_BYTES)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Usage {
    pub jobs: usize,
    pub retained: usize,
    pub high_jobs: usize,
    pub high_retained: usize,
}
#[derive(Debug)]
struct Reservation {
    budget: Arc<Mutex<Accounting>>,
    bytes: usize,
    job: bool,
}
impl Reservation {
    fn new(budget: &Arc<Mutex<Accounting>>, bytes: usize, job: bool) -> Option<Self> {
        let mut b = budget.lock().unwrap();
        if job {
            if b.jobs.checked_add(bytes)? > JOB_BYTES {
                return None;
            }
            b.jobs += bytes;
            b.high_jobs = b.high_jobs.max(b.jobs);
        } else {
            if b.retained.checked_add(bytes)? > RETAINED_BYTES {
                return None;
            }
            b.retained += bytes;
            b.high_retained = b.high_retained.max(b.retained);
        }
        Some(Self {
            budget: budget.clone(),
            bytes,
            job,
        })
    }
}
impl Drop for Reservation {
    fn drop(&mut self) {
        let mut b = self.budget.lock().unwrap();
        if self.job {
            b.jobs -= self.bytes;
        } else {
            b.retained -= self.bytes;
        }
    }
}
struct Entry {
    observation: Arc<Observed>,
    edge: u32,
    outcome: Outcome,
}
/// Transient disk master, source pin and original scratch charge. This never
/// enters the foreground LRU or creates a UI/publication/reuse ticket.
pub struct PendingDiskFill {
    pixels: disk_cache::Pixels,
    observation: SourceObservation,
    edge: u32,
    revision: u64,
    generation: u64,
    namespace: u64,
    _pin: std::fs::File,
    _job: Reservation,
}
pub enum DiskFill { Existing, Prepared(PendingDiskFill), Terminal, Full, Unavailable }
/// One active call by exclusive borrow; a byte-charged LRU plus finite terminal
/// entries. Result/UI/retiring Arc owners remain charged after eviction/clear.
pub struct Core {
    budget: Arc<Mutex<Accounting>>,
    cache: VecDeque<Entry>,
    cache_hits: u64,
    extractions: u64,
    incarnation: Option<(u64, u64)>,
    format_policy: u8,
    representation_serial: u64,
    presentations: bool,
    generation: u64,
    disk: Option<disk_cache::Cache>,
    disk_clear_completed: u64,
}
impl Default for Core {
    fn default() -> Self {
        Self::new()
    }
}
impl Core {
    pub fn disk_fill_available(&self) -> bool { self.disk.as_ref().is_some_and(|d| d.available()) }
    pub fn disk_fill_enabled(&self) -> bool { self.disk.as_ref().is_some_and(|d| d.preferences().enabled) }
    pub fn disk_fill_message(&mut self, message: String) {
        if let Some(disk) = &mut self.disk { disk.background_message(message); }
    }
    pub fn prepare_disk_fill(&mut self, source: &IdentifiedSource, revision: u64,
        cancel: &AtomicBool) -> Result<DiskFill, LoadError> {
        canceled(cancel)?;
        let Some(disk) = self.disk.as_mut().filter(|d| d.available()) else { return Ok(DiskFill::Unavailable); };
        disk.generation(self.generation, cancel);
        canceled(cancel)?;
        let edge = u32::from(disk.preferences().maximum_edge);
        let job = Reservation::new(&self.budget, JOB_BYTES, true).ok_or(LoadError::Busy)?;
        let pin = crate::import_source::open_verified(source).map_err(|_| LoadError::SourceUnavailable)?;
        let observation = SourceObservation::from_source(source);
        if disk.read(&observation, edge, revision, cancel).is_some() { return Ok(DiskFill::Existing); }
        canceled(cancel)?;
        if !disk.available() { return Ok(DiskFill::Unavailable); }
        if !disk.background_room() { return Ok(DiskFill::Full); }
        self.extractions = self.extractions.saturating_add(1);
        let work = carriers::Work::default();
        let mut rejected = Vec::with_capacity(8);
        let mut decode_work = jpeg_progressive::Work::default();
        loop {
            let candidate = match carriers::extract(source, cancel, &work, &rejected) {
                Ok(Some(v)) => v,
                Ok(None) | Err(LoadError::Terminal(_)) => return Ok(DiskFill::Terminal),
                Err(error) => return Err(error),
            };
            match candidate.thumbnail(edge, cancel, &mut decode_work) {
                Ok((width, height, rgba)) => {
                    canceled(cancel)?;
                    return Ok(DiskFill::Prepared(PendingDiskFill {
                        pixels: disk_cache::Pixels { width, height, rgba }, observation, edge,
                        revision, generation: self.generation, namespace: disk.namespace(), _pin: pin, _job: job,
                    }));
                }
                Err(LoadError::Terminal(_)) => {
                    rejected.push(candidate.ordinal);
                    if rejected.len() == 8 { return Ok(DiskFill::Terminal); }
                }
                Err(error) => return Err(error),
            }
        }
    }
    /// Caller freshly revalidates SQL membership/revision/generation first.
    /// The prepared owner's source pin prevents observation replacement until
    /// this write (or discard) actually returns.
    pub fn commit_disk_fill(&mut self, pending: PendingDiskFill, live: &IdentifiedSource,
        cancel: &AtomicBool) -> Result<bool, LoadError> {
        canceled(cancel)?;
        if pending.generation != self.generation || !pending.observation.matches(live) { return Err(LoadError::Stale); }
        let Some(disk) = &mut self.disk else { return Ok(false); };
        if disk.namespace() != pending.namespace || u32::from(disk.preferences().maximum_edge) != pending.edge {
            return Err(LoadError::Stale);
        }
        let written = disk.write_background(&pending.observation, pending.edge, pending.revision,
            &pending.pixels, cancel);
        canceled(cancel)?;
        Ok(written)
    }
    pub fn new() -> Self {
        Self {
            budget: Arc::default(),
            cache: VecDeque::with_capacity(MAX_CACHE_ENTRIES),
            cache_hits: 0,
            extractions: 0,
            incarnation: None,
            format_policy: ARTWORK_FORMAT_POLICY,
            representation_serial: 0,
            presentations: false,
            generation: 0,
            disk: None,
            disk_clear_completed: 0,
        }
    }
    /// One cache/coordinator for independent table and current-card consumers.
    pub fn presentations() -> Self {
        Self {
            presentations: true,
            ..Self::new()
        }
    }
    pub fn set_generation(&mut self, generation: u64) {
        if self.generation != generation {
            self.clear();
            self.generation = generation;
        }
    }
    /// All cache I/O remains on the original artwork worker.
    pub fn attach_disk_cache(
        &mut self,
        paths: crate::storage::AppPaths,
        preferences: disk_cache::Preferences,
        generation: u64,
        installation: Arc<crate::ownership::InstallationGuard>,
    ) {
        self.generation = generation;
        if let Some(reservation) = self.reserve_bridge_metadata(disk_cache::METADATA_BYTES) {
            let mut disk = disk_cache::Cache::open(paths, preferences, generation);
            disk.retain_reservation(reservation);
            disk.retain_installation(installation);
            self.disk = Some(disk);
        }
    }
    pub fn disk_status(&self) -> disk_cache::Status {
        let mut status = self
            .disk
            .as_ref()
            .map_or_else(disk_cache::Status::default, disk_cache::Cache::status);
        status.clear_completed = status.clear_completed.max(self.disk_clear_completed);
        if self.disk.is_none() && self.disk_clear_completed != 0 {
            status.clear_result = Some(Err(
                "Cached thumbnails were not deleted: cache storage was not admitted; normal artwork loading remains active.".into()
            ));
        }
        status
    }
    pub fn disk_needs_checkpoint(&self) -> bool {
        self.disk
            .as_ref()
            .is_some_and(disk_cache::Cache::needs_checkpoint)
    }
    pub fn has_disk_cache(&self) -> bool {
        self.disk.is_some()
    }
    pub fn attach_unavailable_disk_cache(
        &mut self,
        preferences: disk_cache::Preferences,
        generation: u64,
        installation: Arc<crate::ownership::InstallationGuard>,
        message: &str,
    ) {
        self.generation = generation;
        if let Some(reservation) = self.reserve_bridge_metadata(disk_cache::METADATA_BYTES) {
            let mut disk = disk_cache::Cache::unavailable(preferences, generation, message);
            disk.retain_reservation(reservation);
            disk.retain_installation(installation);
            self.disk = Some(disk);
        }
    }
    pub fn disk_checkpoint_result(&mut self, result: Result<(), Arc<str>>) {
        if let Some(disk) = &mut self.disk {
            disk.checkpoint_result(result);
        }
    }
    pub fn disk_preferences(&mut self, preferences: disk_cache::Preferences) {
        if self
            .disk
            .as_ref()
            .is_some_and(|d| d.preferences() != preferences)
        {
            self.clear();
        }
        if let Some(disk) = &mut self.disk {
            disk.set_preferences(preferences, &AtomicBool::new(false));
        }
    }
    pub fn clear_disk_cache(&mut self, serial: u64) {
        self.clear();
        self.disk_clear_completed = self.disk_clear_completed.max(serial);
        if let Some(disk) = &mut self.disk {
            disk.clear(serial, &AtomicBool::new(false));
        }
    }
    pub fn refresh_disk_size(&mut self) {
        if let Some(disk) = &mut self.disk {
            disk.refresh_size(&AtomicBool::new(false));
        }
    }
    pub fn take_disk_cache(&mut self) -> Option<disk_cache::Cache> {
        self.disk.take()
    }
    pub fn cache_hits(&self) -> u64 {
        self.cache_hits
    }
    pub fn extractions(&self) -> u64 {
        self.extractions
    }
    pub fn usage(&self) -> Usage {
        let b = self.budget.lock().unwrap();
        Usage {
            jobs: b.jobs,
            retained: b.retained,
            high_jobs: b.high_jobs,
            high_retained: b.high_retained,
        }
    }
    pub fn clear(&mut self) {
        self.cache.clear();
    }
    /// Startup-only bridge arena lease. It shares this Core's retained domain.
    pub fn reserve_bridge_metadata(&mut self, bytes: usize) -> Option<CopyReservation> {
        Reservation::new(&self.budget, bytes.checked_add(OWNER_CHARGE)?, false).map(CopyReservation)
    }
    pub fn issue_reuse(&mut self, result: &ResultImage) -> Result<ReuseTicket, LoadError> {
        let Outcome::Image(thumbnail) = &result.outcome else {
            return Err(LoadError::InvalidRequest);
        };
        if !Arc::ptr_eq(&self.budget, &result.observation._reservation.budget)
            || !Arc::ptr_eq(&self.budget, &thumbnail._reservation.budget)
            || !self.presentations
                && self.incarnation
                    != Some((result.stamp.library_revision, result.stamp.content_revision))
        {
            return Err(LoadError::Stale);
        }
        let serial = self
            .representation_serial
            .checked_add(1)
            .ok_or(LoadError::Busy)?;
        let charge = reuse_ticket_charge();
        while self
            .usage()
            .retained
            .checked_add(charge)
            .ok_or(LoadError::Busy)?
            > RETAINED_BYTES
        {
            let eligible = self
                .cache
                .iter()
                .position(|entry| {
                    Arc::strong_count(&entry.observation) == 1
                        && match &entry.outcome {
                            Outcome::Image(v) => Arc::strong_count(v) == 1,
                            Outcome::Terminal(_) => true,
                        }
                })
                .ok_or(LoadError::Busy)?;
            self.cache.remove(eligible);
        }
        let lease = Reservation::new(&self.budget, charge, false).ok_or(LoadError::Busy)?;
        self.representation_serial = serial;
        Ok(ReuseTicket(Arc::new(ReuseIdentity {
            observation: result.observation.clone(),
            library: result.stamp.library_revision,
            content: result.stamp.content_revision,
            edge: result.edge,
            width: thumbnail.width(),
            height: thumbnail.height(),
            policy: self.format_policy,
            serial,
            generation: self.generation,
            _lease: lease,
        })))
    }
    pub fn pin_reuse(
        &mut self,
        ticket: &ReuseTicket,
        stamp: DemandStamp,
        source: &IdentifiedSource,
        edge: u32,
        cancel: &AtomicBool,
    ) -> Result<ReusePin, LoadError> {
        canceled(cancel)?;
        let t = &ticket.0;
        if !Arc::ptr_eq(&self.budget, &t._lease.budget)
            || !Arc::ptr_eq(&self.budget, &t.observation._reservation.budget)
            || t.policy != self.format_policy
            || t.policy != ARTWORK_FORMAT_POLICY
            || t.generation != self.generation
            || !self.presentations
                && (self.incarnation != Some((stamp.library_revision, stamp.content_revision))
                    || (t.library, t.content) != (stamp.library_revision, stamp.content_revision))
            || t.edge != edge
            || !t.observation.source.matches(source)
        {
            return Err(LoadError::Stale);
        }
        let file = crate::import_source::open_verified(source)
            .map_err(|_| LoadError::SourceUnavailable)?;
        canceled(cancel)?;
        Ok(ReusePin {
            stamp,
            ticket: ticket.clone(),
            _pin: PublicationPin { _file: file },
        })
    }
    pub fn invalidate(&mut self, observation: &SourceObservation) {
        self.cache.retain(|v| v.observation.source != *observation);
    }
    /// Worker-only admission for a new independent presentation allocation.
    /// Only unpinned cache entries are eligible; live thumbnails and observed
    /// publication/result owners retain both their storage and existing charge.
    pub fn reserve_presentation(
        &mut self,
        thumbnail: &Thumbnail,
        bytes: usize,
    ) -> Option<CopyReservation> {
        if !Arc::ptr_eq(&self.budget, &thumbnail._reservation.budget) {
            return None;
        }
        let charge = bytes.checked_add(OWNER_CHARGE)?;
        if charge > RETAINED_BYTES {
            return None;
        }
        while self.usage().retained.checked_add(charge)? > RETAINED_BYTES {
            let eligible = self.cache.iter().position(|entry| {
                Arc::strong_count(&entry.observation) == 1
                    && match &entry.outcome {
                        Outcome::Image(value) => Arc::strong_count(value) == 1,
                        Outcome::Terminal(_) => true,
                    }
            })?;
            self.cache.remove(eligible);
        }
        thumbnail.reserve_representation(bytes)
    }
    pub fn card_presentation_capacity(&self, bytes: usize) -> PresentationCapacity {
        // A fresh card load also retains an observation through publication.
        PresentationCapacity {
            budget: self.budget.clone(),
            bytes: bytes.saturating_add(2 * OWNER_CHARGE),
        }
    }
    /// Cancellation is nonterminal and never cached. Return is the completion
    /// fence: verified handle, event, buffers and decoder have all retired.
    /// A resource-busy error is retryable only under fresh visible demand.
    pub fn load(
        &mut self,
        request: Request,
        cancel: &AtomicBool,
    ) -> Result<ResultImage, LoadError> {
        self.load_inner(request, cancel, false, None)
    }
    pub fn load_with_disk_check(
        &mut self,
        request: Request,
        cancel: &AtomicBool,
    ) -> (Result<ResultImage, LoadError>, Option<DiskCheck>) {
        let mut check = None;
        let result = self.load_inner(request, cancel, false, Some(&mut check));
        (result, check)
    }
    /// The card's decoded pixels remain in the original job reservation through
    /// publication/discard. Only the independently charged renderer copy lives
    /// in the retained domain. Never cache this transient pixel owner: UI reuse
    /// tickets retain source identity, not the decoded buffer or its job lease.
    pub fn load_card(
        &mut self,
        request: Request,
        cancel: &AtomicBool,
    ) -> Result<ResultImage, LoadError> {
        if !self.presentations || request.stamp.table_scope != 0 {
            return Err(LoadError::InvalidRequest);
        }
        self.load_inner(request, cancel, true, None)
    }
    fn load_inner(
        &mut self,
        request: Request,
        cancel: &AtomicBool,
        transient_card: bool,
        mut disk_check: Option<&mut Option<DiskCheck>>,
    ) -> Result<ResultImage, LoadError> {
        canceled(cancel)?;
        if self.format_policy != ARTWORK_FORMAT_POLICY {
            self.clear();
            self.format_policy = ARTWORK_FORMAT_POLICY;
        }
        if request.edge == 0
            || request.edge
                > if self.presentations {
                    MAX_CARD_EDGE
                } else {
                    MAX_THUMBNAIL_EDGE
                }
            || request.source.path_key.len() > 128
        {
            return Err(LoadError::InvalidRequest);
        }
        // A known library refresh/content incarnation invalidates positive AND
        // negative hints even when source identity/size/mtime compare equal.
        let incarnation = (
            request.stamp.library_revision,
            request.stamp.content_revision,
        );
        if !self.presentations && self.incarnation != Some(incarnation) {
            self.clear();
            self.incarnation = Some(incarnation);
        }
        // Cache lookup performs no I/O. pin_current is the separate final source
        // fence required for both fresh and cached result publication.
        if let Some(index) = self
            .cache
            .iter()
            .position(|v| !transient_card && v.edge == request.edge && v.observation.source.matches(&request.source))
        {
            self.cache_hits = self.cache_hits.saturating_add(1);
            let entry = self.cache.remove(index).unwrap();
            let result = ResultImage {
                stamp: request.stamp,
                observation: entry.observation.clone(),
                outcome: entry.outcome.clone(),
                edge: request.edge,
            };
            self.cache.push_back(entry);
            canceled(cancel)?;
            return Ok(result);
        }
        let mut job = Some(Reservation::new(&self.budget, JOB_BYTES, true).ok_or(LoadError::Busy)?);
        if let Some(disk) = &mut self.disk {
            disk.generation(self.generation, cancel);
        }
        canceled(cancel)?;
        let mut pin = Some(crate::import_source::open_verified(&request.source)
            .map_err(|_| LoadError::SourceUnavailable)?);
        let disk_edge = self
            .disk
            .as_ref()
            .filter(|d| {
                d.available()
                    && request.stamp.table_scope != 0
                    && request.edge <= u32::from(d.preferences().maximum_edge)
            })
            .map(|d| u32::from(d.preferences().maximum_edge));
        let observation = SourceObservation::from_source(&request.source);
        let generation = self.generation;
        let mut record_disk_check = || {
            if let Some(check) = disk_check.take() {
                *check = Some(DiskCheck {
                    observation: observation.clone(),
                    stamp: request.stamp,
                    generation,
                    _pin: pin.take().expect("verified disk check pin"),
                });
            }
        };
        let disk_pixels = disk_edge.and_then(|edge| {
            self.disk
                .as_mut()?
                .read(&observation, edge, request.stamp.library_revision, cancel)
        });
        let decode_edge = disk_edge.unwrap_or(request.edge);
        // Invalidate obsolete positive and negative observations for this object.
        self.cache.retain(|v| {
            v.observation.source.object_key != request.source.path_key
                || v.observation.source.matches(&request.source)
        });
        let work = carriers::Work::default();
        let mut rejected = Vec::with_capacity(8);
        let mut failed = None;
        // One nonrefundable work allowance across all candidate decode retries.
        let mut decode_work = jpeg_progressive::Work::default();
        if disk_pixels.is_some() {
            record_disk_check();
        }
        let mut cached = disk_pixels;
        if cached.is_none() {
            self.extractions = self.extractions.saturating_add(1);
        }
        let outcome = loop {
            let (decoded, ordinal, from_disk) = if let Some(pixels) = cached.take() {
                (Ok((pixels.width, pixels.height, pixels.rgba)), 0, true)
            } else {
                // One candidate/decoder at a time; preserve the common work
                // allowance and existing fallback across rejected candidates.
                match carriers::extract(&request.source, cancel, &work, &rejected) {
                    Ok(Some(candidate)) => (
                        candidate.thumbnail(decode_edge, cancel, &mut decode_work),
                        candidate.ordinal,
                        false,
                    ),
                    Ok(None) => break Outcome::Terminal(failed.unwrap_or(Terminal::Absent)),
                    Err(LoadError::Terminal(t)) => {
                        break Outcome::Terminal(if t == Terminal::Unsupported {
                            failed.unwrap_or(t)
                        } else {
                            t
                        });
                    }
                    Err(e) => return Err(e),
                }
            };
            match decoded {
                Ok((width, height, rgba)) => {
                    let master = disk_cache::Pixels {
                        width,
                        height,
                        rgba,
                    };
                    if !from_disk && let (Some(edge), Some(disk)) = (disk_edge, &mut self.disk)
                        && disk.write(
                            &observation,
                            edge,
                            request.stamp.library_revision,
                            &master,
                            cancel,
                        )
                    {
                        record_disk_check();
                    }
                    canceled(cancel)?;
                    let (width, height, rgba) = if width > request.edge || height > request.edge {
                        decode::resample_rgba(width, height, &master.rgba, request.edge, cancel)?
                    } else {
                        (width, height, master.rgba)
                    };
                    let n = rgba.len() + OWNER_CHARGE;
                    let lease = if transient_card {
                        job.take().expect("original card job reservation")
                    } else {
                        self.make_room(n);
                        Reservation::new(&self.budget, n, false).ok_or(LoadError::Busy)?
                    };
                    break Outcome::Image(Arc::new(Thumbnail {
                        width,
                        height,
                        rgba,
                        _reservation: lease,
                    }));
                }
                Err(LoadError::Terminal(t)) => {
                    failed = Some(t);
                    rejected.push(ordinal);
                    if rejected.len() == 8 {
                        break Outcome::Terminal(Terminal::OverBudget);
                    }
                }
                Err(e) => return Err(e),
            }
        };
        if disk_edge.is_some() && matches!(&outcome, Outcome::Terminal(_)) {
            record_disk_check();
        }
        checkpoint(cancel, 4)?;
        let observation_extent = std::mem::size_of::<Observed>()
            + 2 * std::mem::size_of::<usize>()
            + request.source.path_key.len()
            + std::mem::align_of::<Observed>();
        if request.source.path_key.capacity() > 128 || observation_extent > OWNER_CHARGE {
            return Err(LoadError::InvalidRequest);
        }
        self.make_room(OWNER_CHARGE);
        let lease = Reservation::new(&self.budget, OWNER_CHARGE, false).ok_or(LoadError::Busy)?;
        let observation = Arc::new(Observed {
            source: SourceObservation::from_source(&request.source),
            _reservation: lease,
        });
        if observation.source.object_key.capacity() > 128
            || std::mem::size_of::<Observed>()
                + 2 * std::mem::size_of::<usize>()
                + observation.source.object_key.capacity()
                + std::mem::align_of::<Observed>()
                > OWNER_CHARGE
        {
            return Err(LoadError::InvalidRequest);
        }
        if !transient_card {
            self.cache.push_back(Entry {
                observation: observation.clone(),
                edge: request.edge,
                outcome: outcome.clone(),
            });
        }
        canceled(cancel).inspect_err(|_| {
            if !transient_card { self.cache.pop_back(); }
        })?;
        drop(pin);
        Ok(ResultImage {
            stamp: request.stamp,
            observation,
            outcome,
            edge: request.edge,
        })
    }
    fn make_room(&mut self, bytes: usize) {
        while self.cache.len() >= MAX_CACHE_ENTRIES {
            self.cache.pop_front();
        }
        while self.usage().retained + bytes > RETAINED_BYTES {
            // Removing a live result/ticket cannot release its charged owners.
            // Keep that cache hint through Busy so later demand can reuse it
            // once retiring presentation copies have actually been released.
            let Some(index) = self.cache.iter().position(|entry| {
                Arc::strong_count(&entry.observation) == 1
                    && match &entry.outcome {
                        Outcome::Image(image) => Arc::strong_count(image) == 1,
                        Outcome::Terminal(_) => true,
                    }
            }) else {
                break;
            };
            self.cache.remove(index);
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadError {
    Canceled,
    Stale,
    Busy,
    InvalidRequest,
    SourceUnavailable,
    Terminal(Terminal),
}
fn canceled(cancel: &AtomicBool) -> Result<(), LoadError> {
    if cancel.load(Ordering::Acquire) {
        Err(LoadError::Canceled)
    } else {
        Ok(())
    }
}
fn checkpoint(cancel: &AtomicBool, phase: u8) -> Result<(), LoadError> {
    #[cfg(test)]
    tests::cancel_at(cancel, phase);
    #[cfg(not(test))]
    let _ = phase;
    canceled(cancel)
}
impl From<MetadataError> for LoadError {
    fn from(value: MetadataError) -> Self {
        match value {
            MetadataError::Canceled => Self::Canceled,
            MetadataError::Limit(_) => Self::Terminal(Terminal::OverBudget),
            MetadataError::Unsupported(_) => Self::Terminal(Terminal::Unsupported),
            MetadataError::Io(_) => Self::SourceUnavailable,
            _ => Self::Terminal(Terminal::Malformed),
        }
    }
}
fn malformed<T>() -> Result<T, LoadError> {
    Err(LoadError::Terminal(Terminal::Malformed))
}
fn unsupported<T>() -> Result<T, LoadError> {
    Err(LoadError::Terminal(Terminal::Unsupported))
}
fn over<T>() -> Result<T, LoadError> {
    Err(LoadError::Terminal(Terminal::OverBudget))
}

#[cfg(test)]
#[path = "../../dev/tests/artwork.rs"]
mod tests;
