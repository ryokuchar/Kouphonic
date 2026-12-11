//! One worker for visible artwork and the current system media cover.
//! Composition supplies SQL authority; this module never opens a database or
//! consumes LibraryWorker's playback/query mailbox.
use kouphonic::{
    import_source::{IdentifiedSource, MAX_PATH_BYTES},
    media_controls::{COVER_EDGE, Cover, CoverKey},
    metadata::artwork::{
        self, CopyReservation, DemandStamp, LoadError, Outcome, PresentationCapacity, PublicationPin,
        ResultImage, ReusePin, ReuseTicket, SourceObservation, Thumbnail, Usage, background::Advance,
    },
    query::TrackId,
    worker::artwork_authority::Cancellation,
};
#[cfg(test)]
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak, atomic::Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

// Match the active field table's finite viewport projection. Pixel admission
// still uses the shared retained-byte budget; this is not 240 maximum-edge art.
pub const MAX_VISIBLE: usize = 240;
pub const MAX_UI_IMAGES: usize = 240;
const MAX_WARM: usize = 8;
const DEMAND_SLOTS: usize = 5;
fn arena_charge() -> usize {
    512 + std::mem::size_of::<DemandArena>()
        + DEMAND_SLOTS
            * (std::mem::size_of::<ChargedDemand>()
                + 2 * std::mem::size_of::<usize>()
                + MAX_VISIBLE * std::mem::size_of::<TrackId>()
                + std::mem::align_of::<ChargedDemand>())
        + MAX_VISIBLE * std::mem::size_of::<TrackId>()
}

/// Conservative square-edge admission for visible core+UI copies and eight
/// transitions in the existing retained domain. Physical cell edge is an upper
/// bound;240 rows at256px is not an8MiB promise. Core's48MiB scratch is separate.
/// External retiring owners may still impose backpressure until sole ownership.
pub fn sampling_edge(physical_edge: u32, visible: usize) -> Option<u32> {
    sampling_edge_retiring(physical_edge, visible, 0, 0)
}
/// Only the card's UI copy is retained: its decoded source keeps the original
/// 48MiB job lease until publication. Account for the actual Slint backing plus
/// bounded source/ticket/slot ownership in the existing retained domain.
pub fn card_retained_bytes(width: u32, height: u32) -> Option<usize> {
    slint::SharedPixelBuffer::<slint::Rgba8Pixel>::allocation_bytes_for_size(width, height)?
        .checked_add(4096)
}
pub fn card_sampling_edge(maximum: u32, metadata: usize) -> u32 {
    card_sampling_edge_retiring(maximum, metadata, 0).unwrap_or(1)
}
/// Lower resolution only after actual pressure, accounting for original retired
/// renderer owners, maximum table metadata/minimum pixels and retry headroom.
pub fn card_sampling_edge_retiring(maximum: u32, metadata: usize, retiring: usize) -> Option<u32> {
    let mut edge = maximum.clamp(1, artwork::MAX_CARD_EDGE);
    while edge >= 128 {
        let card = card_retained_bytes(edge, edge)?;
        if metadata.checked_add(card).and_then(|v| v.checked_add(65536))
            .is_some_and(|reserved| sampling_edge_retiring(1, MAX_VISIBLE, retiring, reserved).is_some()) {
            return Some(edge);
        }
        edge -= 1;
    }
    None
}
pub fn sampling_edge_retiring(
    physical_edge: u32,
    visible: usize,
    retiring: usize,
    card: usize,
) -> Option<u32> {
    if visible == 0 || visible > MAX_VISIBLE {
        return None;
    }
    let slots = visible.checked_add(8)?;
    let mut edge = physical_edge.min(artwork::MAX_THUMBNAIL_EDGE);
    while edge > 0 {
        let ui =
            slint::SharedPixelBuffer::<slint::Rgba8Pixel>::allocation_bytes_for_size(edge, edge)?;
        // Existing core thumbnail+observation and UI owner charges:3*512.
        let per = (edge as usize)
            .checked_mul(edge as usize)?
            .checked_mul(4)?
            .checked_add(ui)?
            .checked_add(3 * 512)?;
        let per = per.checked_add(artwork::reuse_ticket_charge())?;
        let available = artwork::RETAINED_BYTES.checked_sub(card.checked_add(retiring)?)?;
        if per.checked_mul(slots)?.checked_add(arena_charge() + 512)? <= available {
            return Some(edge);
        }
        edge -= 1;
    }
    None
}

/// Implement on the existing SQL owner with a reserved request/reply seam.
/// Each call must freshly validate track/nonmissing/source registration, Songs
/// filter or pinned playlist membership, library/content and scope revisions.
/// Preserve stale, Busy and SQL errors separately. Keep sources <= MAX_PATH_BYTES.
/// Calls run on this worker, never on UI/audio/SQL callbacks; cancellation must
/// wake any wait. Returning an old request source is not an implementation.
pub trait SourceAuthority: Send + 'static {
    fn fill_control(&self) -> Option<Arc<artwork::background::Control>> { None }
    fn fill_environment(&self) -> (u64, u64) { (0, 0) }
    fn resolve_fill(&mut self, _: artwork::background::Token, _: Option<TrackId>, _: &Cancellation) -> FillAuthority {
        FillAuthority::Failed("Background thumbnail authority is unavailable".into())
    }
    fn finish_fill(&mut self, _: artwork::background::Token, _: Advance, _: &Cancellation) -> Result<bool, Arc<str>> { Ok(false) }
    fn checkpoint_cache(&mut self, _: &Cancellation) -> Result<(), Arc<str>> {
        Err("No durable cache checkpoint authority is available".into())
    }
    fn generation(&mut self, _: u64) {}
    fn resolve(&mut self, stamp: DemandStamp, cancel: &Cancellation) -> AuthorityResult;
    fn resolve_media(&mut self, _: DemandStamp, _: &CoverKey, _: &Cancellation) -> AuthorityResult {
        AuthorityResult::Stale
    }
    fn resolve_checked(
        &mut self,
        stamp: DemandStamp,
        _: artwork::background::Pass,
        _: &artwork::DiskCheck,
        cancel: &Cancellation,
    ) -> AuthorityResult {
        self.resolve(stamp, cancel)
    }
}
pub enum FillAuthority {
    Current(artwork::background::Token, TrackId, IdentifiedSource),
    End { token: artwork::background::Token, registered: bool },
    Skip(artwork::background::Token, TrackId), Idle, Progress, Stale, Failed(Arc<str>),
}
/// Busy and SQL failure must never become a cached absent picture.
pub enum AuthorityResult {
    Current(IdentifiedSource),
    Stale,
    Unavailable,
    Cancelled,
    Closed,
    Busy,
    Error(Arc<str>),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ViewStamp {
    pub library_revision: u64,
    pub content_revision: u64,
    pub table_scope: u64,
    pub demand_epoch: u64,
}
impl ViewStamp {
    pub fn track(self, track_id: TrackId) -> DemandStamp {
        DemandStamp {
            track_id,
            library_revision: self.library_revision,
            content_revision: self.content_revision,
            table_scope: self.table_scope,
            demand_epoch: self.demand_epoch,
        }
    }
}
pub struct Demand {
    pub view: ViewStamp,
    pub tracks: Vec<TrackId>,
    pub edge: u32,
}
/// Three precharged envelopes. Sentinels are owned by the arena, while their
/// shared lease has no pointer back to the arena (no strong reference cycle).
pub struct ChargedDemand {
    pub view: ViewStamp,
    pub tracks: Vec<TrackId>,
    pub edge: u32,
    tickets: [Option<ReuseTicket>; MAX_VISIBLE],
    retained: [bool; MAX_VISIBLE],
    _lease: Arc<CopyReservation>,
}
impl ChargedDemand {
    fn contains(&self, stamp: DemandStamp) -> bool {
        self.view.track(stamp.track_id) == stamp && self.tracks.contains(&stamp.track_id)
    }
}
struct DemandArena {
    slots: [Arc<ChargedDemand>; DEMAND_SLOTS],
}
impl DemandArena {
    fn release_unused_tickets(&mut self) {
        for slot in &mut self.slots {
            if let Some(free) = Arc::get_mut(slot) {
                for ticket in &mut free.tickets {
                    *ticket = None;
                }
            }
        }
    }
    fn new(core: &mut artwork::Core) -> std::io::Result<Self> {
        let lease = Arc::new(
            core.reserve_bridge_metadata(arena_charge())
                .ok_or_else(|| std::io::Error::other("Artwork demand arena admission failed"))?,
        );
        let arena = Self {
            slots: std::array::from_fn(|_| {
                Arc::new(ChargedDemand {
                    view: ViewStamp {
                        library_revision: 0,
                        content_revision: 0,
                        table_scope: 0,
                        demand_epoch: 0,
                    },
                    tracks: Vec::with_capacity(MAX_VISIBLE),
                    edge: 1,
                    retained: [false; MAX_VISIBLE],
                    tickets: std::array::from_fn(|_| None),
                    _lease: lease.clone(),
                })
            }),
        };
        if arena
            .slots
            .iter()
            .any(|slot| slot.tracks.capacity() > MAX_VISIBLE)
        {
            return Err(std::io::Error::other(
                "Artwork demand arena capacity exceeds its charge",
            ));
        }
        Ok(arena)
    }
    fn build(
        &mut self,
        demand: Demand,
        pool: Option<&UiImages>,
        retained: impl Fn(TrackId) -> bool,
    ) -> Result<Arc<ChargedDemand>, &'static str> {
        self.release_unused_tickets();
        // Preserve the original three table envelopes; two additional envelopes
        // belong solely to the coalesced card lane under the same byte lease.
        let range = if demand.view.table_scope == 0 {
            3..DEMAND_SLOTS
        } else {
            0..3
        };
        let slot = self.slots[range]
            .iter_mut()
            .find(|s| Arc::strong_count(s) == 1)
            .ok_or("Artwork demand arena is busy")?;
        let payload = Arc::get_mut(slot).expect("unique original arena sentinel");
        payload.view = demand.view;
        payload.edge = demand.edge;
        payload.tracks.clear();
        payload.tracks.extend_from_slice(&demand.tracks);
        for ticket in &mut payload.tickets {
            *ticket = None;
        }
        payload.retained.fill(false);
        if let Some(pool) = pool {
            for (i, track) in payload.tracks.iter().enumerate() {
                let ticket = pool.ticket(*track, demand.view, demand.edge);
                payload.retained[i] = ticket.is_some() && retained(*track);
                if !payload.retained[i] {
                    payload.tickets[i] = ticket;
                }
            }
        }
        Ok(slot.clone())
    }
}
impl Demand {
    fn valid(&self) -> bool {
        self.tracks.len() <= MAX_VISIBLE
            && self.tracks.capacity() <= MAX_VISIBLE
            && (1..=if self.view.table_scope == 0 {
                artwork::MAX_CARD_EDGE
            } else {
                artwork::MAX_THUMBNAIL_EDGE
            })
                .contains(&self.edge)
            && (self.view.table_scope != 0 || self.tracks.len() == 1)
            && self
                .tracks
                .iter()
                .enumerate()
                .all(|(i, t)| !self.tracks[..i].contains(t))
    }
    fn contains(&self, stamp: DemandStamp) -> bool {
        self.view.track(stamp.track_id) == stamp && self.tracks.contains(&stamp.track_id)
    }
}
pub enum Completion {
    /// Pin remains alive across the UI stamp check and image commit/discard.
    Ready {
        image: ResultImage,
        ticket: Option<ReuseTicket>,
        _pin: PublicationPin,
        _decision: PresentationDecision,
    },
    Reuse {
        reuse: ReusePin,
        _decision: PresentationDecision,
    },
    Unavailable(DemandStamp),
    ResourceBusy(DemandStamp),
    AuthorityError(DemandStamp, Arc<str>),
    Closed(DemandStamp),
}
impl Completion {
    pub fn stamp(&self) -> DemandStamp {
        match self {
            Self::Ready { image, .. } => image.stamp,
            Self::Reuse { reuse, .. } => reuse.stamp,
            Self::Unavailable(s)
            | Self::ResourceBusy(s)
            | Self::AuthorityError(s, _)
            | Self::Closed(s) => *s,
        }
    }
}
struct State {
    cache_startup_cancel: Cancellation,
    cache_preferences: Option<artwork::disk_cache::Preferences>,
    cache_clear: u64,
    cache_scan: bool,
    cache_status: artwork::disk_cache::Status,
    closed: bool,
    latest: Option<Arc<ChargedDemand>>,
    latest_start: usize,
    live: Option<Arc<ChargedDemand>>,
    cancel: Cancellation,
    result: Option<Completion>,
    epoch: u64,
    decision: Option<u64>,
    serial: u64,
    card_latest: Option<Arc<ChargedDemand>>,
    card_live: Option<Arc<ChargedDemand>>,
    card_cancel: Cancellation,
    card_epoch: u64,
    decision_card: bool,
    media_key: Option<CoverKey>,
    media_pending: bool,
    media_cancel: Cancellation,
    media_result: Option<Cover>,
    media_retry: Option<MediaRetry>,
    media_retried_sql: bool,
    generation: u64,
    adopted_generation: u64,
    presentation_request: Option<(u64, Arc<Thumbnail>, usize)>,
    presentation_reply: Option<(u64, Option<CopyReservation>)>,
    trim_cache: bool,
    #[cfg(test)]
    retirement_requested: u64,
    #[cfg(test)]
    retirement_serviced: u64,
}
impl State {
    fn cache_control_pending(&self) -> bool {
        self.cache_preferences.is_some() || self.cache_clear != 0 || self.cache_scan
    }
}
struct Mailbox {
    state: Mutex<State>,
    wake: Condvar,
    ready: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}
impl Mailbox {
    fn service_media<'a>(
        &'a self,
        mut state: MutexGuard<'a, State>,
        core: &mut artwork::Core,
        authority: &mut impl SourceAuthority,
    ) -> MutexGuard<'a, State> {
        let key = state.media_key.clone().expect("pending media cover");
        let cancel = state.media_cancel.clone();
        let generation = state.generation;
        state.media_pending = false;
        drop(state);
        authority.generation(generation);
        let result = if key.generation == generation {
            load_media_cover(core, authority, key, &cancel)
        } else {
            Ok(None)
        };
        let mut state = self.state.lock().unwrap();
        if !state.closed && !cancel.flag().load(Ordering::Acquire) && state.generation == generation {
            match result {
                Ok(cover) => state.media_result = cover,
                Err(MediaRetry::Sql(_)) if state.media_retried_sql => (),
                Err(retry) => state.media_retry = Some(retry),
            }
        }
        state
    }

    fn ready(&self) {
        let callback = self.ready.lock().unwrap().clone();
        if let Some(callback) = callback {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| callback()));
        }
    }
}
/// Owning a completion pauses cache filling until its actual commit/discard.
/// A stale completion cannot acknowledge a newer decision.
pub struct PresentationDecision {
    mailbox: Weak<Mailbox>,
    serial: u64,
}
impl Drop for PresentationDecision {
    fn drop(&mut self) {
        if let Some(mailbox) = self.mailbox.upgrade() {
            let mut state = mailbox.state.lock().unwrap();
            if state.decision == Some(self.serial) {
                state.decision = None;
                state.presentation_request = None;
                state.presentation_reply = None;
            }
            // Retired card completions can still own the original scratch
            // reservation. Their actual drop wakes a blocked disk-only fill,
            // without acknowledging or changing any successor decision.
            mailbox.wake.notify_all();
        }
    }
}
// Scope0 is reserved for the typed current-card consumer; SQL ScopeTokens
// are nonzero. Keep its demand and cancellation independent of table scopes.
fn retire_lane(state: &mut State, card: bool) -> Option<Completion> {
    if card {
        state.card_cancel.cancel();
        state.card_latest = None;
        state.card_live = None;
    } else {
        state.cancel.cancel();
        state.latest = None;
        state.live = None;
    }
    if state.decision_card == card {
        state.decision = None;
        state.presentation_request = None;
        state.presentation_reply = None;
    }
    if state
        .result
        .as_ref()
        .is_some_and(|r| (r.stamp().table_scope == 0) == card)
    {
        state.result.take()
    } else {
        None
    }
}
// Run only on the artwork worker, including while the result/decision is held.
fn service_presentation(state: &mut State, core: &mut artwork::Core) -> bool {
    if let Some((serial, thumbnail, bytes)) = state.presentation_request.take()
        && state.decision == Some(serial)
        && !(if state.decision_card {
            &state.card_cancel
        } else {
            &state.cancel
        })
        .flag()
        .load(Ordering::Acquire)
    {
        state.presentation_reply = Some((serial, core.reserve_presentation(&thumbnail, bytes)));
        return true;
    }
    false
}
#[derive(Debug)]
pub struct Shutdown {
    pub disk_cache: Option<artwork::disk_cache::Cache>,
    pub usage: Usage,
    pub cache_hits: u64,
    pub extractions: u64,
}
pub struct ArtworkWorker {
    background: Option<Arc<artwork::background::Control>>,
    mailbox: Arc<Mailbox>,
    join: Option<JoinHandle<Shutdown>>,
    arena: Arc<Mutex<Option<DemandArena>>>,
    #[cfg(test)]
    synchronous_retirement: AtomicBool,
}
impl ArtworkWorker {
    pub fn start(authority: impl SourceAuthority) -> std::io::Result<Self> {
        Self::start_cached(authority, None)
    }
    pub fn start_cached(
        authority: impl SourceAuthority,
        cache: Option<(
            kouphonic::storage::AppPaths,
            artwork::disk_cache::Preferences,
            u64,
            Arc<kouphonic::ownership::InstallationGuard>,
        )>,
    ) -> std::io::Result<Self> {
        Self::start_inner(authority, cache, None)
    }
    pub fn start_prepared(
        authority: impl SourceAuthority,
        core: artwork::Core,
    ) -> std::io::Result<Self> {
        Self::start_inner(authority, None, Some(core))
    }
    fn start_inner(
        mut authority: impl SourceAuthority,
        cache: Option<(
            kouphonic::storage::AppPaths,
            artwork::disk_cache::Preferences,
            u64,
            Arc<kouphonic::ownership::InstallationGuard>,
        )>,
        prepared: Option<artwork::Core>,
    ) -> std::io::Result<Self> {
        let mut core = prepared.unwrap_or_else(artwork::Core::presentations);
        let background = authority.fill_control();
        let cache_startup_cancel = Cancellation::default();
        let arena = Arc::new(Mutex::new(Some(DemandArena::new(&mut core)?)));
        let worker_arena = arena.clone();
        let mailbox = Arc::new(Mailbox {
            state: Mutex::new(State {
                cache_startup_cancel: cache_startup_cancel.clone(),
                cache_preferences: None,
                cache_clear: 0,
                cache_scan: false,
                cache_status: artwork::disk_cache::Status::default(),
                closed: false,
                latest: None,
                latest_start: 0,
                live: None,
                cancel: Cancellation::default(),
                result: None,
                epoch: 0,
                decision: None,
                serial: 0,
                card_latest: None,
                card_live: None,
                card_cancel: Cancellation::default(),
                card_epoch: 0,
                decision_card: false,
                media_key: None,
                media_pending: false,
                media_cancel: Cancellation::default(),
                media_result: None,
                media_retry: None,
                media_retried_sql: false,
                generation: 0,
                adopted_generation: 0,
                presentation_request: None,
                presentation_reply: None,
                trim_cache: false,
                #[cfg(test)]
                retirement_requested: 0,
                #[cfg(test)]
                retirement_serviced: 0,
            }),
            wake: Condvar::new(),
            ready: Mutex::new(None),
        });
        let work = mailbox.clone();
        if let Some(background) = &background {
            let lease = core.reserve_bridge_metadata(artwork::background::METADATA_BYTES)
                .ok_or_else(|| std::io::Error::other("Thumbnail background metadata admission failed"))?;
            let weak = Arc::downgrade(&mailbox);
            background.attach(Arc::new(move || {
                if let Some(work) = weak.upgrade() {
                    let _state = work.state.lock().unwrap(); work.wake.notify_all();
                }
            }), lease);
            background.preferences(cache.as_ref().map_or_else(|| core.disk_fill_enabled(), |v| v.1.enabled));
        }
        let worker_background = background.clone();
        let join = thread::Builder::new()
            .name("table-artwork".into())
            .spawn(move || {
                if let Some((paths, preferences, generation, installation)) = cache {
                    core.attach_disk_cache(paths, preferences, generation, installation);
                    if core.disk_needs_checkpoint() {
                        core.disk_checkpoint_result(
                            authority.checkpoint_cache(&cache_startup_cancel),
                        );
                    }
                    work.state.lock().unwrap().cache_status = core.disk_status();
                }
                work.state.lock().unwrap().cache_status = core.disk_status();
                let mut previous_card = false;
                let mut previous_media = false;
                let mut next_fill = Instant::now();
                let mut fill_environment = authority.fill_environment();
                loop {
                    let (demand, cancel, start) = {
                        let mut state = work.state.lock().unwrap();
                        loop {
                            // The previous local demand has actually retired.
                            // Free only hints; live image owners keep their leases.
                            if std::mem::take(&mut state.trim_cache) {
                                core.clear();
                            }
                            if let Some(arena) = worker_arena.lock().unwrap().as_mut() {
                                arena.release_unused_tickets();
                            }
                            #[cfg(test)]
                            if state.retirement_serviced != state.retirement_requested {
                                state.retirement_serviced = state.retirement_requested;
                                work.wake.notify_all();
                            }
                            if worker_background.is_some() {
                                let environment = authority.fill_environment();
                                if environment != fill_environment {
                                    fill_environment = environment; next_fill = Instant::now();
                                }
                                state.generation = state.generation.max(environment.0);
                            }
                            core.set_generation(state.generation);
                            if service_presentation(&mut state, &mut core) {
                                drop(state);
                                work.ready();
                                state = work.state.lock().unwrap();
                            }
                            // Take only finite intents under the mailbox lock.
                            // Cache filesystem work never holds up a UI callback.
                            if state.cache_control_pending() {
                                let preferences = state.cache_preferences.take();
                                let clear = std::mem::take(&mut state.cache_clear);
                                let scan = std::mem::take(&mut state.cache_scan);
                                drop(state);
                                if let Some(preferences) = preferences {
                                    core.disk_preferences(preferences);
                                    if let Some(background) = &worker_background { background.invalidated(); }
                                }
                                if clear != 0 {
                                    core.clear_disk_cache(clear);
                                    // Old scopes were dropped at Clear intent.
                                    // Replay any later accepted scopes if their
                                    // images were written before this serial fence.
                                    if let Some(background) = &worker_background { background.invalidated(); }
                                }
                                if scan {
                                    core.refresh_disk_size();
                                }
                                state = work.state.lock().unwrap();
                                state.cache_status = core.disk_status();
                                work.wake.notify_all();
                                // An intent queued during I/O may already have
                                // signaled the condvar while we had no waiter.
                                if !state.closed && state.cache_control_pending() {
                                    continue;
                                }
                            }
                            if state.closed {
                                break;
                            }
                            let presentation = state.latest.is_some() || state.card_latest.is_some();
                            if state.media_pending
                                && (!previous_media || !presentation || state.result.is_some() || state.decision.is_some())
                                && core.usage().jobs == 0
                            {
                                previous_media = true;
                                state = work.service_media(state, &mut core, &mut authority);
                                continue;
                            }
                            if presentation {
                                break;
                            }
                            if state.result.is_none() && state.decision.is_none()
                                && let Some(background) = &worker_background {
                                if Instant::now() < next_fill {
                                    let delay = next_fill.saturating_duration_since(Instant::now());
                                    state = work.wake.wait_timeout(state, delay).unwrap().0;
                                    continue;
                                }
                                if let Some((token, cancel)) = background.next_for(fill_environment.0, fill_environment.1, core.disk_fill_available()) {
                                    drop(state);
                                    let started = Instant::now();
                                    let wait_release = service_disk_fill(&mut authority, &mut core, background, token, &cancel);
                                    background.finished(token);
                                    // Match the last job's wall time to leave room for
                                    // other work. Foreground demand can interrupt the gap.
                                    next_fill = Instant::now() + started.elapsed().max(Duration::from_millis(2));
                                    state = work.state.lock().unwrap();
                                    state.cache_status = core.disk_status();
                                    if wait_release && core.usage().jobs != 0 && !state.closed
                                        && state.latest.is_none() && state.card_latest.is_none()
                                        && !state.media_pending
                                        && !state.cache_control_pending() {
                                        // Test the real budget while holding the
                                        // same mailbox lock used by completion
                                        // Drop's wake. No timed Busy/SQL retry.
                                        state = work.wake.wait(state).unwrap();
                                    }
                                    continue;
                                }
                            }
                            state = work.wake.wait(state).unwrap();
                        }
                        if state.closed {
                            break;
                        }
                        core.set_generation(state.generation);
                        authority.generation(state.generation);
                        // Alternate when both lanes have work. A changing card
                        // cannot starve the table; a table gets at least one image
                        // before yielding, retaining its exact continuation offset.
                        let card = state.card_latest.is_some()
                            && (!previous_card || state.latest.is_none());
                        previous_card = card;
                        previous_media = false;
                        if card {
                            (
                                state.card_latest.take().unwrap(),
                                state.card_cancel.clone(),
                                0,
                            )
                        } else {
                            (
                                state.latest.take().unwrap(),
                                state.cancel.clone(),
                                state.latest_start,
                            )
                        }
                    };
                    let mut serviced = false;
                    for (track_index, track) in demand.tracks.iter().enumerate().skip(start) {
                        if demand.retained[track_index] {
                            continue;
                        }
                        if cancel.flag().load(Ordering::Acquire) {
                            break;
                        }
                        // Backpressure precedes source lookup and pixel allocation.
                        let mut state = work.state.lock().unwrap();
                        while !state.closed
                            && (state.result.is_some() || state.decision.is_some())
                            && !cancel.flag().load(Ordering::Acquire)
                        {
                            if service_presentation(&mut state, &mut core) {
                                drop(state);
                                work.ready();
                                state = work.state.lock().unwrap();
                                continue;
                            }
                            // A table result occupies the UI publication slot
                            // without holding the decoder's scratch reservation.
                            if state.media_pending && core.usage().jobs == 0 {
                                state = work.service_media(state, &mut core, &mut authority);
                                continue;
                            }
                            state = work.wake.wait(state).unwrap();
                        }
                        if state.closed || cancel.flag().load(Ordering::Acquire) {
                            break;
                        }
                        // Yield between table images, never in a live decoder.
                        if demand.view.table_scope != 0
                            && serviced
                            && (state.card_latest.is_some() || state.media_pending)
                        {
                            if state.latest.is_none() {
                                state.latest = Some(demand.clone());
                                state.latest_start = track_index;
                            }
                            break;
                        }
                        state.decision_card = demand.view.table_scope == 0;
                        state.serial = state
                            .serial
                            .checked_add(1)
                            .expect("artwork decision IDs exhausted");
                        let serial = state.serial;
                        drop(state);
                        serviced = true;
                        let stamp = demand.view.track(*track);
                        // A ticket has no pixels and is not publication authority.
                        // Fresh SQL, verified source pin, then second fresh SQL
                        // all run on this same original worker.
                        let reused = demand.tickets[track_index].as_ref().and_then(|ticket| {
                            let AuthorityResult::Current(source) =
                                authority.resolve(stamp, &cancel)
                            else {
                                return None;
                            };
                            if !source_bounded(&source) {
                                return None;
                            }
                            let reuse = core
                                .pin_reuse(ticket, stamp, &source, demand.edge, cancel.flag())
                                .ok()?;
                            let AuthorityResult::Current(live) = authority.resolve(stamp, &cancel)
                            else {
                                return None;
                            };
                            (source_bounded(&live) && reuse.ticket.matches_source(&live))
                                .then_some(reuse)
                        });
                        let completion = if let Some(reuse) = reused {
                            Completion::Reuse {
                                reuse,
                                _decision: PresentationDecision {
                                    mailbox: Arc::downgrade(&work),
                                    serial,
                                },
                            }
                        } else {
                            
                            match authority.resolve(stamp, &cancel) {
                                AuthorityResult::Current(source) if source_bounded(&source) => {
                                    let request = artwork::Request { stamp, source, edge: demand.edge };
                                    let fill_pass = worker_background.as_ref().and_then(|background| {
                                        if stamp.table_scope == 0 || !core.disk_fill_available() {
                                            return None;
                                        }
                                        let (generation, revision) = authority.fill_environment();
                                        if (generation, revision) != (fill_environment.0, stamp.library_revision) {
                                            return None;
                                        }
                                        background.foreground_pass(generation, revision)
                                    });
                                    let (loaded, check) = if fill_pass.is_some() {
                                        core.load_with_disk_check(request, cancel.flag())
                                    } else if demand.view.table_scope == 0 {
                                        (core.load_card(request, cancel.flag()), None)
                                    } else {
                                        (core.load(request, cancel.flag()), None)
                                    };
                                    let live = if let Some((pass, check)) = fill_pass.zip(check.as_ref()) {
                                        // The original pin outlives the SQL receipt even
                                        // when renderer admission refused the result.
                                        Some(authority.resolve_checked(stamp, pass, check, &cancel))
                                    } else {
                                        None
                                    };
                                    match loaded {
                                        Ok(image) => match live.unwrap_or_else(|| authority.resolve(stamp, &cancel)) {
                                            AuthorityResult::Current(live)
                                                if source_bounded(&live) =>
                                            {
                                                match image.pin_current(stamp, &live, cancel.flag())
                                                {
                                                    Ok(pin) => match if matches!(
                                                        &image.outcome,
                                                        Outcome::Image(_)
                                                    ) {
                                                        core.issue_reuse(&image).map(Some)
                                                    } else {
                                                        Ok(None)
                                                    } {
                                                        Ok(ticket) => Completion::Ready {
                                                            image,
                                                            ticket,
                                                            _pin: pin,
                                                            _decision: PresentationDecision {
                                                                mailbox: Arc::downgrade(&work),
                                                                serial,
                                                            },
                                                        },
                                                        Err(LoadError::Busy) => {
                                                            Completion::ResourceBusy(stamp)
                                                        }
                                                        Err(_) => continue,
                                                    },
                                                    Err(_) => continue,
                                                }
                                            }
                                            AuthorityResult::Busy => {
                                                Completion::ResourceBusy(stamp)
                                            }
                                            AuthorityResult::Error(error) => {
                                                Completion::AuthorityError(stamp, error)
                                            }
                                            AuthorityResult::Unavailable => {
                                                Completion::Unavailable(stamp)
                                            }
                                            AuthorityResult::Closed => Completion::Closed(stamp),
                                            _ => continue,
                                        },
                                        Err(LoadError::SourceUnavailable) => {
                                            Completion::Unavailable(stamp)
                                        }
                                        Err(LoadError::Busy) => Completion::ResourceBusy(stamp),
                                        Err(_) => continue,
                                    }
                                }
                                AuthorityResult::Busy => Completion::ResourceBusy(stamp),
                                AuthorityResult::Error(error) => {
                                    Completion::AuthorityError(stamp, error)
                                }
                                AuthorityResult::Unavailable => Completion::Unavailable(stamp),
                                AuthorityResult::Closed => Completion::Closed(stamp),
                                _ => continue,
                            }
                        };
                        let mut state = work.state.lock().unwrap();
                        state.cache_status = core.disk_status();
                        if state.closed
                            || cancel.flag().load(Ordering::Acquire)
                            || !demand.contains(completion.stamp())
                        {
                            break;
                        }
                        debug_assert!(state.result.is_none());
                        state.decision = matches!(
                            &completion,
                            Completion::Ready { .. } | Completion::Reuse { .. }
                        )
                        .then_some(serial);
                        state.result = Some(completion);
                        work.wake.notify_all();
                        drop(state);
                        work.ready();
                    }
                }
                core.clear();
                Shutdown {
                    disk_cache: core.take_disk_cache(),
                    usage: core.usage(),
                    cache_hits: core.cache_hits(),
                    extractions: core.extractions(),
                }
            })?;
        Ok(Self {
            background,
            mailbox,
            join: Some(join),
            arena,
            #[cfg(test)]
            synchronous_retirement: AtomicBool::new(false),
        })
    }
    pub fn cache_preferences(&self, preferences: artwork::disk_cache::Preferences) {
        if let Some(background) = &self.background { background.preferences(preferences.enabled); }
        let mut state = self.mailbox.state.lock().unwrap();
        if state.closed {
            return;
        }
        let table = retire_lane(&mut state, false);
        let card = retire_lane(&mut state, true);
        state.cache_preferences = Some(preferences);
        self.mailbox.wake.notify_all();
        drop(state);
        drop(table);
        drop(card);
    }
    /// The callback must only queue a coalesced event, never synchronously present.
    pub fn set_ready_wake(&self, callback: Arc<dyn Fn() + Send + Sync>) {
        *self.mailbox.ready.lock().unwrap() = Some(callback);
        // Attaching after a fast result cannot lose that result's first wake.
        let ready = { let state = self.mailbox.state.lock().unwrap();
            state.result.is_some() || state.presentation_reply.is_some() };
        if ready { self.mailbox.ready(); }
    }
    pub fn clear_cache(&self, serial: u64) {
        if serial == 0 { return; }
        if let Some(background) = &self.background { background.clear(); }
        let mut state = self.mailbox.state.lock().unwrap();
        if state.closed || serial == 0 {
            return;
        }
        let table = retire_lane(&mut state, false);
        let card = retire_lane(&mut state, true);
        state.cache_clear = serial;
        self.mailbox.wake.notify_all();
        drop(state);
        drop(table);
        drop(card);
    }
    pub fn background_fill(&self) -> Option<&Arc<artwork::background::Control>> {
        self.background.as_ref()
    }
    pub fn refresh_cache_size(&self) {
        let mut state = self.mailbox.state.lock().unwrap();
        if !state.closed {
            state.cache_scan = true;
            self.mailbox.wake.notify_all();
        }
    }
    pub fn cache_status(&self) -> artwork::disk_cache::Status {
        let mut status = self.mailbox.state.lock().unwrap().cache_status.clone();
        if let Some(error) = self.background.as_ref().and_then(|b| b.error()) {
            status.message = Some(match status.message {
                Some(message) => format!("{message} {error}"), None => error.to_string(),
            });
        }
        status
    }
    /// Replaces the sole latest demand, cancels active work and drops stale slot.
    /// Epochs are strictly increasing for this worker lifetime, including Back.
    pub fn demand(&self, demand: Demand) -> Result<(), &'static str> {
        self.demand_reusing(demand, None).map(|_| ())
    }
    pub fn demand_reusing(
        &self,
        demand: Demand,
        pool: Option<&UiImages>,
    ) -> Result<Arc<ChargedDemand>, &'static str> {
        self.demand_visible(demand, pool, |_| false)
    }
    pub fn demand_visible(
        &self,
        demand: Demand,
        pool: Option<&UiImages>,
        retained: impl Fn(TrackId) -> bool,
    ) -> Result<Arc<ChargedDemand>, &'static str> {
        if !demand.valid() {
            return Err("Invalid or unbounded artwork demand");
        }
        let payload = self
            .arena
            .lock()
            .unwrap()
            .as_mut()
            .ok_or("Artwork demand arena is closed")?
            .build(demand, pool, retained)?;
        let mut state = self.mailbox.state.lock().unwrap();
        let demand = &payload;
        let card = demand.view.table_scope == 0;
        if state.closed
            || demand.view.demand_epoch <= if card { state.card_epoch } else { state.epoch }
        {
            return Err("Retired artwork demand");
        }
        let old_result = retire_lane(&mut state, card);
        if card {
            state.card_cancel = Cancellation::default();
            state.card_epoch = demand.view.demand_epoch;
            state.card_live = Some(payload.clone());
            state.card_latest = Some(payload.clone());
        } else {
            state.cancel = Cancellation::default();
            state.epoch = demand.view.demand_epoch;
            state.live = Some(payload.clone());
            if demand.retained[..demand.tracks.len()].iter().any(|&retained| !retained) {
                state.latest = Some(payload.clone());
            }
            state.latest_start = 0;
        }
        if (card || state.latest.is_some()) && let Some(background) = &self.background {
            background.preempt();
        }
        self.mailbox.wake.notify_all();
        drop(state);
        drop(old_result);
        Ok(payload)
    }
    pub fn retire(&self) {
        self.retire_consumer(false);
    }
    pub fn retire_card(&self) {
        self.retire_consumer(true);
    }
    fn retire_consumer(&self, card: bool) {
        let mut state = self.mailbox.state.lock().unwrap();
        let old = retire_lane(&mut state, card);
        // Remember the boundary even if restore queues demand before this
        // original worker services cancellation. Replacement alone keeps cache.
        state.trim_cache |= state.live.is_none() && state.card_live.is_none();
        #[cfg(test)]
        let boundary = if self.synchronous_retirement.load(Ordering::Acquire) {
            state.retirement_requested += 1;
            Some(state.retirement_requested)
        } else {
            None
        };
        self.mailbox.wake.notify_all();
        drop(state);
        drop(old);
        #[cfg(test)]
        if let Some(boundary) = boundary {
            let mut state = self.mailbox.state.lock().unwrap();
            while state.retirement_serviced < boundary {
                let (next, timeout) = self
                    .mailbox
                    .wake
                    .wait_timeout(state, std::time::Duration::from_secs(5))
                    .unwrap();
                assert!(
                    !timeout.timed_out(),
                    "original artwork retirement sweep timed out"
                );
                state = next;
            }
        }
    }
    /// Force the original worker to finish its cancellation/sweep before retire
    /// returns, exposing session owners released after the wake deterministically.
    #[cfg(test)]
    pub(crate) fn synchronous_retirement_for_test(&self) {
        self.synchronous_retirement.store(true, Ordering::Release);
    }
    #[cfg(test)]
    pub(crate) fn unused_tickets_for_test(&self) -> usize {
        self.arena
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .slots
            .iter()
            .filter(|slot| Arc::strong_count(slot) == 1)
            .map(|slot| {
                slot.tickets
                    .iter()
                    .filter(|ticket| ticket.is_some())
                    .count()
            })
            .sum()
    }
    pub fn generation(&self, generation: u64) {
        let mut state = self.mailbox.state.lock().unwrap();
        if state.adopted_generation >= generation {
            return;
        }
        let old_table = retire_lane(&mut state, false);
        let old_card = retire_lane(&mut state, true);
        let old_media = replace_media_key(&mut state, None);
        state.adopted_generation = generation;
        state.generation = state.generation.max(generation);
        self.mailbox.wake.notify_all();
        drop(state);
        drop(old_table);
        drop(old_card);
        drop(old_media);
    }
    /// One committed playback target and at most one unpublished cover.
    pub fn media_cover(&self, key: Option<CoverKey>) -> Option<Cover> {
        let mut state = self.mailbox.state.lock().unwrap();
        if state.closed {
            return None;
        }
        let old = if state.media_key == key {
            if !state.media_retry.as_ref().is_some_and(MediaRetry::ready) {
                return state.media_result.take();
            }
            state.media_retried_sql |= matches!(state.media_retry.take(), Some(MediaRetry::Sql(_)));
            state.media_pending = true;
            None
        } else {
            replace_media_key(&mut state, key)
        };
        if state.media_pending && let Some(background) = &self.background {
            background.preempt();
        }
        self.mailbox.wake.notify_all();
        drop(state);
        drop(old);
        None
    }
    /// Composition also compares its live scope/revisions and stable row identity
    /// immediately before applying the completion. No I/O occurs in this call.
    pub fn poll(&self, current: ViewStamp) -> Option<Completion> {
        let mut state = self.mailbox.state.lock().unwrap();
        if (state.result.as_ref()?.stamp().table_scope == 0) != (current.table_scope == 0) {
            return None;
        }
        let result = state.result.take()?;
        self.mailbox.wake.notify_all();
        let stamp = result.stamp();
        let current = (if current.table_scope == 0 {
            &state.card_live
        } else {
            &state.live
        })
        .as_ref()
        .is_some_and(|demand| {
            demand.view == current
                && current.track(stamp.track_id) == stamp
                && demand.tracks.contains(&stamp.track_id)
        });
        drop(state);
        current.then_some(result)
    }
    fn reserve_presentation(&self, completion: &Completion, bytes: usize) -> bool {
        let Completion::Ready {
            image, _decision, ..
        } = completion
        else {
            return false;
        };
        let Outcome::Image(thumbnail) = &image.outcome else {
            return false;
        };
        let mut state = self.mailbox.state.lock().unwrap();
        if state.closed
            || state.decision != Some(_decision.serial)
            || state.presentation_request.is_some()
            || state.presentation_reply.is_some()
        {
            return false;
        }
        state.presentation_request = Some((_decision.serial, thumbnail.clone(), bytes));
        self.mailbox.wake.notify_all();
        true
    }
    fn presentation_reply(&self, completion: &Completion) -> Option<Option<CopyReservation>> {
        let Completion::Ready { _decision, .. } = completion else {
            return None;
        };
        let mut state = self.mailbox.state.lock().unwrap();
        if state.presentation_reply.as_ref()?.0 != _decision.serial {
            return None;
        }
        state.presentation_reply.take().map(|(_, lease)| lease)
    }
    pub fn has_result(&self) -> bool {
        self.mailbox.state.lock().unwrap().result.is_some()
    }
    fn close(&mut self) -> Shutdown {
        if let Some(background) = &self.background { background.clear(); }
        // Release sentinels before waking close. Otherwise the worker can take
        // its final usage snapshot while UI is still dropping the arena.
        self.arena.lock().unwrap().take();
        let (old_result, old_media) = {
            let mut state = self.mailbox.state.lock().unwrap();
            state.cancel.cancel();
            state.card_cancel.cancel();
            state.cache_startup_cancel.cancel();
            state.card_latest = None;
            state.card_live = None;
            state.decision = None;
            state.presentation_request = None;
            state.presentation_reply = None;
            let old_result = state.result.take();
            state.latest = None;
            state.live = None;
            (old_result, replace_media_key(&mut state, None))
        };
        // Completion::Drop may lock this mailbox. Release our queued result
        // outside its lock, before allowing the worker's final usage snapshot.
        drop(old_result);
        drop(old_media);
        {
            let mut state = self.mailbox.state.lock().unwrap();
            state.closed = true;
            self.mailbox.wake.notify_all();
        }
        self.join
            .take()
            .expect("original worker owner")
            .join()
            .expect("artwork worker panicked")
    }
    /// Clears a full result slot, wakes backpressure, cancels actual I/O and joins
    /// the original owner. No deadline/detach or replacement thread is used.
    pub fn shutdown(mut self) -> Shutdown {
        self.close()
    }
}

impl Drop for ArtworkWorker {
    fn drop(&mut self) {
        if self.join.is_some() {
            self.close();
        }
    }
}

fn replace_media_key(state: &mut State, key: Option<CoverKey>) -> Option<Cover> {
    state.media_cancel.cancel();
    state.media_cancel = Cancellation::default();
    state.media_pending = key.is_some();
    state.media_key = key;
    state.media_retry = None;
    state.media_retried_sql = false;
    state.media_result.take()
}

enum MediaRetry {
    Capacity(PresentationCapacity),
    Sql(Instant),
}
impl MediaRetry {
    fn ready(&self) -> bool {
        match self {
            Self::Capacity(capacity) => capacity.available(),
            Self::Sql(when) => Instant::now() >= *when,
        }
    }
}

fn media_source(value: AuthorityResult) -> Result<Option<IdentifiedSource>, MediaRetry> {
    match value {
        AuthorityResult::Current(source) if source_bounded(&source) => Ok(Some(source)),
        AuthorityResult::Busy => Err(MediaRetry::Sql(Instant::now() + Duration::from_millis(250))),
        _ => Ok(None),
    }
}

fn load_media_cover(
    core: &mut artwork::Core,
    authority: &mut impl SourceAuthority,
    key: CoverKey,
    cancel: &Cancellation,
) -> Result<Option<Cover>, MediaRetry> {
    let stamp = DemandStamp {
        track_id: key.target.track,
        library_revision: key.generation,
        content_revision: 0,
        table_scope: 0,
        demand_epoch: key.target.incarnation,
    };
    let Some(source) = media_source(authority.resolve_media(stamp, &key, cancel))? else {
        return Ok(None);
    };
    let image = match core.load_card(artwork::Request { stamp, source, edge: COVER_EDGE }, cancel.flag()) {
        Ok(image) => image,
        Err(LoadError::Busy) => return Err(MediaRetry::Capacity(core.card_presentation_capacity(0))),
        Err(_) => return Ok(None),
    };
    let Outcome::Image(ref pixels) = image.outcome else {
        return Ok(None);
    };
    let Some(live) = media_source(authority.resolve_media(stamp, &key, cancel))? else {
        return Ok(None);
    };
    let Ok(pin) = image.pin_current(stamp, &live, cancel.flag()) else {
        return Ok(None);
    };
    Cover::encode(key, core, pixels, pin).map_err(MediaRetry::Capacity)
}
fn service_disk_fill(authority: &mut impl SourceAuthority, core: &mut artwork::Core,
    background: &artwork::background::Control, token: artwork::background::Token,
    cancel: &Cancellation) -> bool {
    let (token, track, source) = match authority.resolve_fill(token, None, cancel) {
        FillAuthority::Current(bound, track, source) if !token.cleanup_only && source_bounded(&source) => (bound, track, source),
        FillAuthority::Current(bound, track, _) if !token.cleanup_only => {
            finish_disk_scope(authority, core, background, bound, Advance::Unavailable(track), cancel);
            return false;
        }
        FillAuthority::End { token, registered } => {
            finish_disk_scope(authority, core, background, token, Advance::End { removed: !registered }, cancel); return false;
        }
        FillAuthority::Skip(token, track) => {
            finish_disk_scope(authority, core, background, token, Advance::Unavailable(track), cancel); return false;
        }
        FillAuthority::Idle => {
            if token.cleanup_only { background.cleanup_finished(token, false); } else { background.idle(token); }
            return false;
        }
        FillAuthority::Progress => {
            if token.cleanup_only { background.cleanup_finished(token, true); }
            return false;
        }
        FillAuthority::Failed(error) => {
            if token.cleanup_only { background.cleanup_error(token, &error); }
            else { core.disk_fill_message(format!("Background thumbnails paused: {error}")); background.quota(token); }
            return false;
        }
        _ => return false,
    };
    if !background.current(token) { return false; }
    match core.prepare_disk_fill(&source, token.revision, cancel.flag()) {
        Ok(artwork::DiskFill::Existing | artwork::DiskFill::Terminal) => {
            finish_disk_scope(authority, core, background, token, Advance::Checked(track), cancel);
        }
        Ok(artwork::DiskFill::Full) => {
            core.disk_fill_message("Background thumbnails paused at the cache limit; visible demand remains available.".into());
            background.quota(token);
        }
        Ok(artwork::DiskFill::Unavailable) => background.quota(token),
        Ok(artwork::DiskFill::Prepared(pending)) => {
            if !background.current(token) { return false; }
            match authority.resolve_fill(token, Some(track), cancel) {
                FillAuthority::Current(live_token, live_track, live) if live_token == token && live_track == track && source_bounded(&live)
                    && background.current(token) && authority.fill_environment() == (token.generation, token.revision) => {
                    match core.commit_disk_fill(pending, &live, cancel.flag()) {
                        Ok(true) => finish_disk_scope(authority, core, background, token, Advance::Checked(track), cancel),
                        Ok(false) => background.quota(token),
                        Err(LoadError::Canceled | LoadError::Stale) => (),
                        Err(error) => {
                            core.disk_fill_message(format!("Background thumbnail write paused: {error:?}")); background.quota(token);
                        }
                    }
                }
                FillAuthority::Failed(error) => {
                    core.disk_fill_message(format!("Background thumbnail validation paused: {error}")); background.quota(token);
                }
                _ => (),
            }
        }
        Err(LoadError::SourceUnavailable) => finish_disk_scope(authority, core, background, token, Advance::Unavailable(track), cancel),
        Err(LoadError::Busy) => return true,
        Err(LoadError::Canceled | LoadError::Stale) => (),
        Err(error) => {
            core.disk_fill_message(format!("Background thumbnail preparation paused: {error:?}")); background.quota(token);
        }
    }
    false
}
fn finish_disk_scope(authority: &mut impl SourceAuthority, core: &mut artwork::Core,
    background: &artwork::background::Control, token: artwork::background::Token,
    advance: Advance, cancel: &Cancellation) {
    if !background.current(token) { return; }
    if let Err(error) = authority.finish_fill(token, advance, cancel) {
        core.disk_fill_message(format!("Background thumbnail progress was not recorded: {error}"));
        background.quota(token);
    }
}
fn source_bounded(s: &IdentifiedSource) -> bool {
    s.path_bytes.len() <= MAX_PATH_BYTES
        && s.path_bytes.capacity() <= MAX_PATH_BYTES
        && s.path_key.len() <= 128
        && s.path_key.capacity() <= 128
        && s.path.as_os_str().len() <= MAX_PATH_BYTES / 2
}

/// RGBA8 straight-alpha / shared thumbnail policy. Refresh/content incarnations
/// invalidate even unchanged identity/size/mtime hints. Scope is a fence, not a
/// pixel-copy key; a source shared by several visible tracks uses one slot.
#[derive(Clone, Debug)]
struct PixelKey {
    ticket: ReuseTicket,
    library_revision: u64,
    content_revision: u64,
    width: u32,
    height: u32,
    format_policy: u8,
}
impl PartialEq for PixelKey {
    fn eq(&self, other: &Self) -> bool {
        self.ticket.observation() == other.ticket.observation()
            && self.ticket.generation() == other.ticket.generation()
            && self.library_revision == other.library_revision
            && self.content_revision == other.content_revision
            && self.width == other.width
            && self.height == other.height
            && self.format_policy == other.format_policy
    }
}
impl Eq for PixelKey {}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SlotState {
    Active,
    Warm,
    Retiring,
    Free,
}
struct UiSlot {
    key: Option<PixelKey>,
    state: SlotState,
    used: u64,
    tracks: Vec<TrackId>,
    image: Option<slint::Image>,
    // Declaration/drop order matters: pixels retire before their lease.
    buffer: slint::SharedPixelBuffer<slint::Rgba8Pixel>,
    _pixels: CopyReservation,
}
impl UiSlot {
    fn retire(&mut self) {
        self.image = None;
        self.key = None;
        self.tracks.clear();
        self.state = SlotState::Retiring;
    }
}
/// Holds verified source/result and worker acknowledgment through the actual
/// synchronous UI commit/discard. Do not keep only an Image clone before commit.
pub struct ImagePublication {
    stamp: DemandStamp,
    image: slint::Image,
    _completion: Completion,
}
impl ImagePublication {
    pub fn stamp(&self) -> DemandStamp {
        self.stamp
    }
    pub fn image(&self) -> &slint::Image {
        &self.image
    }
    pub fn commit<R>(self, apply: impl FnOnce(DemandStamp, slint::Image) -> R) -> R {
        let Self {
            stamp,
            image,
            _completion,
        } = self;
        let result = apply(stamp, image);
        drop(_completion);
        result
    }
}
struct PendingImage {
    completion: Completion,
    requested: bool,
    replacing: bool,
}
#[derive(Clone, Copy, Debug, Default)]
pub struct PoolUsage {
    pub slots: usize,
    pub active: usize,
    pub warm: usize,
    pub retiring: usize,
    pub bytes: usize,
    pub high_slots: usize,
    pub high_bytes: usize,
    pub allocations: u64,
    pub reuses: u64,
    pub releases: u64,
}
/// Bounded CPU-pixel pool for the pinned software renderer. Its Image/scene
/// clones share this allocation; there is no invented per-cover texture charge.
/// The native window framebuffer is separate and requires native measurement.
///
/// Composition clears evicted/hidden TableCells and realized image properties,
/// then calls set_visible/retire. Call progress on existing composition turns
/// only while pending. No frame guess, COW probe, or retry timer proves release.
/// Destroy window/models/clones, then require try_shutdown=true before dropping.
#[derive(Default)]
pub struct UiImages {
    slots: Vec<UiSlot>,
    visible: Option<(ViewStamp, Vec<TrackId>)>,
    pending: Option<PendingImage>,
    clock: u64,
    counters: PoolUsage,
    admission_blocked: bool,
    replacing_card: bool,
}
impl UiImages {
    pub fn release_serial(&self) -> u64 {
        self.counters.releases
    }
    pub fn retiring_bytes(&self) -> usize {
        self.slots
            .iter()
            .filter(|s| s.state == SlotState::Retiring)
            .map(|s| {
                s.buffer
                    .allocation_bytes()
                    .unwrap_or(artwork::RETAINED_BYTES)
                    + 512
            })
            .sum()
    }
    /// Cancel a pending publication while retaining already admitted pixels.
    pub fn admission_failed(&mut self) {
        self.admission_blocked = true;
    }
    pub fn take_blocked(&mut self) -> bool {
        std::mem::take(&mut self.admission_blocked)
    }
    pub fn cancel_pending(&mut self) {
        self.pending = None;
    }
    fn ticket(&self, track: TrackId, view: ViewStamp, edge: u32) -> Option<ReuseTicket> {
        self.slots.iter().find_map(|s| {
            let key = s.key.as_ref()?;
            (s.state == SlotState::Active
                && s.tracks.contains(&track)
                && key.ticket.edge() == edge
                && key.ticket.incarnations() == (view.library_revision, view.content_revision))
                .then(|| key.ticket.clone())
        })
    }
    /// Call after dropping/rebinding evicted cell/property owners. At most240
    /// identities; hiding/navigation uses retire, not a hidden parent alone.
    pub fn set_visible(&mut self, demand: &Demand) -> Result<(), &'static str> {
        if !demand.valid() {
            return Err("Invalid or unbounded artwork demand");
        }
        self.set_visible_data(demand.view, &demand.tracks);
        Ok(())
    }
    pub fn set_visible_payload(&mut self, demand: &ChargedDemand) {
        self.set_visible_data(demand.view, &demand.tracks);
    }
    fn set_visible_data(&mut self, view: ViewStamp, tracks: &[TrackId]) {
        self.visible = Some((view, tracks.to_vec()));
        if self
            .pending
            .as_ref()
            .is_some_and(|p| !self.current(p.completion.stamp()))
        {
            self.pending = None;
        }
        for slot in &mut self.slots {
            let Some(key) = &slot.key else {
                continue;
            };
            if key.format_policy != artwork::ARTWORK_FORMAT_POLICY
                || key.library_revision != view.library_revision
                || key.content_revision != view.content_revision
            {
                slot.retire();
                continue;
            }
            slot.tracks.retain(|id| tracks.contains(id));
            slot.state = if slot.tracks.is_empty() {
                SlotState::Warm
            } else {
                SlotState::Active
            };
        }
        self.trim_warm();
        self.sweep();
    }
    fn current(&self, stamp: DemandStamp) -> bool {
        self.visible.as_ref().is_some_and(|(view, ids)| {
            view.track(stamp.track_id) == stamp && ids.contains(&stamp.track_id)
        })
    }
    /// Own exactly one latest pending completion/pin until commit/discard. The
    /// worker cannot fill its core cache past this decision. None is loading or
    /// resource pressure, never terminal absence. Compare live stamp/row again
    /// when applying the returned image, and request repaint on changed cells.
    pub fn offer(
        &mut self,
        worker: &ArtworkWorker,
        completion: Completion,
    ) -> Result<Option<ImagePublication>, Completion> {
        self.pending = None;
        if !self.current(completion.stamp()) {
            return Ok(None);
        }
        if let Completion::Reuse { reuse, .. } = &completion {
            let stamp = reuse.stamp;
            let Some(slot) = self.slots.iter().find(|s| {
                s.state == SlotState::Active
                    && s.tracks.contains(&stamp.track_id)
                    && s.key
                        .as_ref()
                        .is_some_and(|k| k.ticket.id() == reuse.ticket.id())
            }) else {
                return Err(completion);
            };
            let Some(image) = slot.image.clone() else {
                return Err(completion);
            };
            self.counters.reuses += 1;
            return Ok(Some(ImagePublication {
                stamp,
                image,
                _completion: completion,
            }));
        }
        if !matches!(&completion, Completion::Ready { image, .. } if matches!(image.outcome, Outcome::Image(_)))
        {
            // Return retryable ResourceBusy/terminal decisions to composition;
            // never silently convert waiting resources into terminal absence.
            return Err(completion);
        }
        self.pending = Some(PendingImage {
            completion,
            requested: false,
            replacing: false,
        });
        Ok(self.progress(worker))
    }
    /// Existing composition polls call this while has_pending is true. Bounded
    /// retirement scans also run on visible demand changes and explicit retire.
    pub fn progress(&mut self, worker: &ArtworkWorker) -> Option<ImagePublication> {
        self.sweep_slots(true);
        let mut pending = self.pending.take()?;
        let stamp = pending.completion.stamp();
        if !self.current(stamp) {
            return None;
        }
        let Completion::Ready {
            image: result,
            ticket,
            ..
        } = &pending.completion
        else {
            return None;
        };
        let Outcome::Image(thumbnail) = &result.outcome else {
            return None;
        };
        let key = PixelKey {
            ticket: ticket.clone()?,
            library_revision: stamp.library_revision,
            content_revision: stamp.content_revision,
            width: thumbnail.width(),
            height: thumbnail.height(),
            format_policy: artwork::ARTWORK_FORMAT_POLICY,
        };
        self.clock = self.clock.saturating_add(1);
        if let Some(index) = self.slots.iter().position(|s| s.key.as_ref() == Some(&key)) {
            // A new requested edge can produce identical native-size pixels.
            // Keep the Image, but promote the newly pinned provenance so the
            // next viewport may validate reuse at that admitted edge.
            self.slots[index].key = Some(key);
            self.activate(index, stamp.track_id);
            let image = self.slots[index].image.as_ref().unwrap().clone();
            self.sweep();
            return Some(ImagePublication {
                stamp,
                image,
                _completion: pending.completion,
            });
        }
        // Break the replacement/count dependency BEFORE admitting new pixels.
        // Remaining tracks sharing an old representation keep it Active. When
        // this was its last track, drop only our Image and retain sentinel/lease
        // until actual unique ownership. Composition can now clear that track's
        // displayed Image through retirement_request rather than await a result
        // whose admission itself needs those old pixels to retire.
        pending.replacing |= self.retire_replaced(stamp.track_id);
        self.sweep_slots(true);
        // Keep a small warm LRU. All active, warm, free and retiring slots share
        // the same count/byte domain; clones cannot create a second arena.
        if !self.slots.iter().any(|s| compatible_free(s, &key))
            && (self.slots.len() >= MAX_UI_IMAGES
                || self
                    .slots
                    .iter()
                    .filter(|s| s.state == SlotState::Warm)
                    .count()
                    >= MAX_WARM)
        {
            self.evict_warm();
            self.sweep_slots(true);
        }
        if let Some(index) = self.slots.iter().position(|s| compatible_free(s, &key)) {
            let slot = &mut self.slots[index];
            // sweep's earlier success is not the mutation proof: test again
            // with the same exclusive borrow that supplies the writable slice.
            let pixels = slot
                .buffer
                .try_make_mut_slice_unique()
                .expect("free sentinel is sole owner");
            for (pixel, rgba) in pixels.iter_mut().zip(thumbnail.rgba().as_chunks::<4>().0) {
                *pixel = slint::Rgba8Pixel::new(rgba[0], rgba[1], rgba[2], rgba[3]);
            }
            slot.key = Some(key);
            slot.state = SlotState::Active;
            slot.used = self.clock;
            slot.tracks.push(stamp.track_id);
            let image = slint::Image::from_rgba8(slot.buffer.clone());
            slot.image = Some(image.clone());
            self.counters.reuses += 1;
            self.activate(index, stamp.track_id);
            self.replacing_card = false;
            self.sweep();
            return Some(ImagePublication {
                stamp,
                image,
                _completion: pending.completion,
            });
        }
        // Incompatible storage may be released ONLY after sweep proved unique.
        if let Some(index) = self.slots.iter().position(|s| s.state == SlotState::Free) {
            drop(self.slots.remove(index));
        }
        if self.slots.len() >= MAX_UI_IMAGES {
            self.admission_blocked = true;
            self.pending = Some(pending);
            return None;
        }
        let bytes = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::allocation_bytes_for_size(
            key.width, key.height,
        )?;
        if pending.requested {
            match worker.presentation_reply(&pending.completion) {
                Some(Some(lease)) => {
                    let buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                        thumbnail.rgba(),
                        key.width,
                        key.height,
                    );
                    assert_eq!(buffer.allocation_bytes(), Some(bytes));
                    let image = slint::Image::from_rgba8(buffer.clone());
                    self.slots.push(UiSlot {
                        key: Some(key),
                        state: SlotState::Active,
                        used: self.clock,
                        tracks: vec![stamp.track_id],
                        image: Some(image.clone()),
                        buffer,
                        _pixels: lease,
                    });
                    self.activate(self.slots.len() - 1, stamp.track_id);
                    self.counters.allocations += 1;
                    self.observe_high();
                    self.replacing_card = false;
                    self.sweep();
                    return Some(ImagePublication {
                        stamp,
                        image,
                        _completion: pending.completion,
                    });
                }
                Some(None) => {
                    self.admission_blocked = true;
                    pending.requested = false;
                    self.evict_warm();
                    self.sweep_slots(true);
                }
                None => {}
            }
        } else {
            pending.requested = worker.reserve_presentation(&pending.completion, bytes);
        }
        self.pending = Some(pending);
        None
    }
    /// A current key miss has pre-retired this track's previous representation.
    /// Clear/rebind its sparse cell AND realized Image sources on the UI thread,
    /// then use an existing composition turn to call progress. This one bounded
    /// notice lasts through commit/discard/cancel; no acknowledgment or elapsed
    /// frame is an ownership proof. The sentinel's unique check remains decisive.
    pub fn retirement_request(&self) -> Option<DemandStamp> {
        self.pending
            .as_ref()
            .filter(|p| p.replacing)
            .map(|p| p.completion.stamp())
    }
    fn retire_replaced(&mut self, track: TrackId) -> bool {
        let mut replaced = false;
        for slot in &mut self.slots {
            if !slot.tracks.contains(&track) {
                continue;
            }
            replaced = true;
            slot.tracks.retain(|id| *id != track);
            if slot.tracks.is_empty() {
                slot.retire();
            }
        }
        replaced
    }
    fn activate(&mut self, index: usize, track: TrackId) {
        // One track has at most one current representation. Source observation,
        // edge and dimensions can change while the track remains visible.
        for (other, slot) in self.slots.iter_mut().enumerate() {
            if other == index {
                slot.state = SlotState::Active;
                slot.used = self.clock;
                if !slot.tracks.contains(&track) {
                    slot.tracks.push(track);
                }
            } else if matches!(slot.state, SlotState::Active | SlotState::Warm) {
                slot.tracks.retain(|id| *id != track);
                if slot.tracks.is_empty() {
                    slot.state = SlotState::Warm;
                }
            }
        }
        self.trim_warm();
    }
    fn trim_warm(&mut self) {
        while self
            .slots
            .iter()
            .filter(|s| s.state == SlotState::Warm)
            .count()
            > MAX_WARM
        {
            self.evict_warm();
        }
    }
    fn evict_warm(&mut self) {
        if let Some(index) = self
            .slots
            .iter()
            .enumerate()
            .filter(|(_, s)| s.state == SlotState::Warm)
            .min_by_key(|(_, s)| s.used)
            .map(|(i, _)| i)
        {
            self.slots[index].retire();
        }
    }
    pub fn sweep(&mut self) {
        self.sweep_slots(self.pending.is_some() || self.replacing_card);
        if self.replacing_card {
            let mut spare = false;
            self.slots.retain(|slot| {
                slot.state != SlotState::Free || !std::mem::replace(&mut spare, true)
            });
        }
    }
    fn sweep_slots(&mut self, keep_free: bool) {
        for slot in &mut self.slots {
            if slot.state == SlotState::Retiring
                && slot.buffer.try_make_mut_slice_unique().is_some()
            {
                slot.state = SlotState::Free;
                self.counters.releases = self.counters.releases.saturating_add(1);
            }
        }
        if !keep_free {
            // A settled/shrunk demand keeps only Active + the admitted warm LRU.
            // Retiring external owners remain charged until a later real sweep.
            self.slots.retain(|slot| slot.state != SlotState::Free);
        }
    }
    pub fn invalidate(&mut self, source: &SourceObservation) {
        // Core invalidation is paired on the worker by the next refreshed
        // library/content incarnation, including its negative cache.
        self.pending = None;
        for slot in &mut self.slots {
            if slot
                .key
                .as_ref()
                .is_some_and(|k| k.ticket.observation() == source)
            {
                slot.retire();
            }
        }
        self.sweep();
    }
    pub fn retire(&mut self) {
        self.retire_slots(false);
    }
    /// Save at most one still-charged buffer for the pending card replacement.
    /// Retirement clears its old image and key before it can be written again.
    pub fn retire_for_card_replacement(&mut self) {
        self.retire_slots(true);
    }
    pub fn finish_card_replacement(&mut self) {
        self.replacing_card = false;
        self.sweep();
    }
    fn retire_slots(&mut self, replacing_card: bool) {
        self.replacing_card = replacing_card;
        self.pending = None;
        self.visible = None;
        for slot in &mut self.slots {
            slot.retire();
        }
        self.sweep();
    }
    /// False retains every nonunique sentinel/lease; destroy remaining model,
    /// temporary Image and renderer/scene owners, then call again. No wait timer.
    pub fn try_shutdown(&mut self) -> bool {
        self.retire();
        self.slots.retain(|s| s.state != SlotState::Free);
        self.slots.is_empty()
    }
    pub fn has_pending(&self) -> bool {
        self.pending.is_some()
    }
    pub fn representations(&self) -> usize {
        self.slots.len()
    }
    pub fn usage(&self) -> PoolUsage {
        let mut usage = self.counters;
        usage.slots = self.slots.len();
        usage.bytes = self
            .slots
            .iter()
            .map(|s| s.buffer.allocation_bytes().expect("admitted extent"))
            .sum();
        usage.active = self
            .slots
            .iter()
            .filter(|s| s.state == SlotState::Active)
            .count();
        usage.warm = self
            .slots
            .iter()
            .filter(|s| s.state == SlotState::Warm)
            .count();
        usage.retiring = self
            .slots
            .iter()
            .filter(|s| s.state == SlotState::Retiring)
            .count();
        usage
    }
    fn observe_high(&mut self) {
        let usage = self.usage();
        self.counters.high_slots = self.counters.high_slots.max(usage.slots);
        self.counters.high_bytes = self.counters.high_bytes.max(usage.bytes);
    }
}
fn compatible_free(slot: &UiSlot, key: &PixelKey) -> bool {
    slot.state == SlotState::Free
        && slot.buffer.width() == key.width
        && slot.buffer.height() == key.height
}
impl Drop for UiImages {
    fn drop(&mut self) {
        self.pending = None;
        for mut slot in self.slots.drain(..) {
            slot.retire();
            if slot.buffer.try_make_mut_slice_unique().is_none() {
                // Contract violation: fail closed rather than undercharge live
                // external pixels. The shutdown owner must retain the pool and
                // complete try_shutdown, not abandon it with live clones.
                std::mem::forget(slot);
            }
        }
    }
}

#[cfg(test)]
library_fixture_tests! {
    #[path = "../../dev/tests/artwork_pool.rs"]
    mod pool_tests;
}
