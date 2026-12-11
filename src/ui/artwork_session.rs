//! One worker, pool and accounting domain retained through actual renderer teardown.
use super::library_intent::table_artwork::{
    ArtworkWorker, ChargedDemand, Completion, Demand, Shutdown, UiImages, ViewStamp,
    sampling_edge_retiring,
};
use super::{
    MainWindow,
    lifecycle::{TerminalDisposition, TerminalRecovery, TerminalWake},
    table_authority::{ScopeBinding, SqlAuthority},
    table_binding::Binding,
};
use super::{
    collections_binding::{WidthAdoption, WidthCommitProof},
    table_binding::RetainRefusal,
};
use kouphonic::{
    application::ApplicationSnapshot,
    media_controls::{Cover, CoverKey},
    metadata::artwork::Outcome,
    worker::{artwork_authority::Client, collections::selection::ScopeStamp},
};
use slint::ComponentHandle;
use std::sync::Arc;
use std::thread::JoinHandle;

#[derive(Default)]
pub struct Session {
    card_preferences: kouphonic::settings::ArtworkPreferences,
    cache_preferences: kouphonic::metadata::artwork::disk_cache::Preferences,
    cache_attached: bool,
    cache_storage_admitted: bool,
    cache_serial: u64,
    cache_pending: Option<u64>,
    cache_settings_visible: bool,
    cache_status_key: Option<kouphonic::metadata::artwork::disk_cache::Status>,
    pub pool: UiImages,
    card_pool: UiImages,
    card_target: Option<Arc<kouphonic::metadata::artwork::DisplayTarget>>,
    card_demand: Option<Arc<ChargedDemand>>,
    card_epoch: u64,
    card_retry: bool,
    card_allowance: usize,
    card_pressure_edge: Option<u32>,
    generation: u64,
    generation_clock: Option<kouphonic::metadata::artwork::Generation>,
    waiting_releases: bool,
    releases: (u64, u64),
    worker: Option<ArtworkWorker>,
    scope: Option<ScopeBinding>,
    bound_scope: Option<ScopeStamp>,
    suspended: Option<(ScopeStamp, u64)>,
    demand: Option<Arc<ChargedDemand>>,
    epoch: u64,
    retry: bool,
    sampling_wait: Option<(u64, u64, usize)>,
    physical_edge: u32,
    window_suspended: bool,
    closed: bool,
    join: Option<JoinHandle<Shutdown>>,
    pub shutdown: Option<Shutdown>,
    cleanup_started: bool,
    cleanup_failed: bool,
    cleanup_error: Option<String>,
    cleanup_recovery: TerminalRecovery,
    #[cfg(test)]
    cleanup_spawn_failures: u8,
    #[cfg(test)]
    hold_presentation: bool,
}
impl Session {
    /// System media covers use the committed playback source even in the tray.
    pub fn media_cover(
        &self,
        snapshot: &ApplicationSnapshot,
        enabled: bool,
    ) -> (Option<CoverKey>, Option<Cover>) {
        let Some(worker) = self.worker.as_ref().filter(|_| !self.closed) else {
            return (None, None);
        };
        let Some(clock) = &self.generation_clock else {
            return (None, None);
        };
        let generation = snapshot.artwork_generation;
        let key = snapshot
            .artwork_target
            .as_ref()
            .filter(|target| {
                enabled
                    && snapshot.playing == Some(target.track)
                    && clock.current() == generation
            })
            .map(|target| CoverKey { target: target.clone(), generation });
        if key.is_some() {
            worker.generation(generation);
        }
        let cover = worker.media_cover(key.clone());
        if key.is_some() && clock.current() != generation {
            worker.media_cover(None);
            return (None, None);
        }
        (key, cover)
    }
    pub fn set_ready_wake(&self, callback: Arc<dyn Fn() + Send + Sync>) {
        if let Some(worker) = &self.worker { worker.set_ready_wake(callback); }
    }
    /// Window visibility is separate from scope, display target and shutdown.
    /// Retire pixel demand without replacing any worker or releasing its charge
    /// ahead of the original renderer/worker owners.
    pub fn set_window_active(&mut self, view: &MainWindow, table: &Binding, active: bool) {
        if self.closed {
            return;
        }
        let suspended = !active;
        if self.window_suspended != suspended {
            self.window_suspended = suspended;
            if suspended {
                self.invalidate_pixels(view, table);
            }
        }
        if suspended {
            // Lifecycle calls this even when Ready/sort gates defer present().
            // A later original renderer release can reclaim pixels while hidden.
            self.pool.sweep();
            self.card_pool.sweep();
        }
    }
    /// Hold real completions for a composed Down/Up interval. Original worker,
    /// source/pin, result, budgets and close/retirement ownership stay intact.
    #[cfg(test)]
    pub(super) fn hold_presentation_for_test(&mut self, hold: bool) {
        self.hold_presentation = hold;
    }
    /// Deterministic retry-state fixture over an already admitted original demand.
    /// The actual worker/result/pin and all budgets remain unchanged.
    #[cfg(test)]
    pub(super) fn stage_viewport_retry_for_test(&mut self) -> u64 {
        assert!(!self.closed && self.worker.is_some() && self.demand.is_some());
        self.retry = true;
        self.epoch
    }
    #[cfg(test)]
    pub(super) fn viewport_retry_probe(&self) -> (u64, bool, bool) {
        (
            self.epoch,
            self.retry,
            self.worker.as_ref().is_some_and(ArtworkWorker::has_result),
        )
    }
    pub fn suspend_width(&mut self, proof: &WidthCommitProof) -> Result<(), RetainRefusal> {
        if self.closed || self.worker.is_none() {
            return Err(RetainRefusal::Unavailable);
        }
        if self.bound_scope != Some(proof.old_scope()) || self.suspended.is_some() {
            return Err(RetainRefusal::Stale);
        }
        self.pool.cancel_pending();
        self.demand = None;
        if let Some(worker) = &self.worker {
            worker.retire();
        }
        self.retry = false;
        self.sampling_wait = None;
        if let Some(scope) = &self.scope {
            scope.replace(None);
        }
        self.bound_scope = None;
        self.suspended = Some((proof.old_scope(), proof.request_id()));
        Ok(())
    }
    pub fn width_preflight(&self, proof: &WidthAdoption) -> Result<(), RetainRefusal> {
        if self.closed || self.worker.is_none() || self.demand.is_some() {
            return Err(RetainRefusal::Unavailable);
        }
        if self.suspended != Some((proof.old_scope(), proof.request_id())) {
            Err(RetainRefusal::Stale)
        } else {
            Ok(())
        }
    }
    pub fn adopt_width(&mut self, proof: &WidthAdoption) -> Result<(), RetainRefusal> {
        self.width_preflight(proof)?;
        if let Some(scope) = &self.scope {
            scope.replace(Some(proof.new_scope().token));
        }
        self.bound_scope = Some(proof.new_scope());
        self.suspended = None;
        Ok(())
    }
    /// Deterministic pre-spawn refusal only; keep the same original worker,
    /// pool and cleanup protocol. No production failure policy is changed.
    #[cfg(test)]
    pub(super) fn inject_cleanup_spawn_failures(&mut self, failures: u8) {
        assert!(!self.cleanup_started && self.join.is_none() && self.worker.is_some());
        self.cleanup_spawn_failures = failures;
    }
    pub fn attach(&mut self, client: Client) -> std::io::Result<()> {
        self.attach_inner(client, None, None)
    }
    pub fn attach_cached(
        &mut self,
        client: Client,
        preferences: kouphonic::metadata::artwork::disk_cache::Preferences,
    ) -> std::io::Result<()> {
        self.attach_inner(client, Some(preferences), None)
    }
    pub fn attach_prepared(
        &mut self,
        client: Client,
        preferences: kouphonic::metadata::artwork::disk_cache::Preferences,
        core: kouphonic::metadata::artwork::Core,
    ) -> std::io::Result<()> {
        self.attach_inner(client, Some(preferences), Some(core))
    }
    fn attach_inner(
        &mut self,
        client: Client,
        preferences: Option<kouphonic::metadata::artwork::disk_cache::Preferences>,
        prepared: Option<kouphonic::metadata::artwork::Core>,
    ) -> std::io::Result<()> {
        if self.closed || self.worker.is_some() || self.join.is_some() {
            return Err(std::io::Error::other(
                "Artwork session already attached or closed.",
            ));
        }
        self.generation_clock = Some(client.generation_clock());
        let cache = preferences
            .filter(|_| prepared.is_none())
            .and_then(|preferences| {
                client.cache_paths().map(|paths| {
                    (
                        paths,
                        preferences,
                        client.generation_clock().current(),
                        client.cache_installation(),
                    )
                })
            });
        self.cache_storage_admitted = cache.is_some()
            || prepared
                .as_ref()
                .is_some_and(kouphonic::metadata::artwork::Core::has_disk_cache);
        let (authority, scope) = SqlAuthority::new(client);
        scope.card(self.card_target.as_deref().cloned());
        self.worker = Some(if let Some(core) = prepared {
            ArtworkWorker::start_prepared(authority, core)?
        } else {
            ArtworkWorker::start_cached(authority, cache)?
        });
        if let Some(preferences) = preferences {
            self.cache_preferences = preferences;
            self.cache_attached = true;
        }
        self.worker.as_ref().unwrap().generation(self.generation);
        self.scope = Some(scope);
        Ok(())
    }
    /// UI-only intent/projection seam. No file access or waits in these methods.
    pub fn cache_controls(&mut self, view: &MainWindow, table: &Binding) {
        if !self.cache_attached || self.closed {
            return;
        }
        let preferences = kouphonic::metadata::artwork::disk_cache::Preferences {
            enabled: view.get_thumbnail_cache_enabled(),
            maximum_edge: view.get_thumbnail_cache_edge().clamp(32, 256) as u16,
        };
        if preferences != self.cache_preferences {
            self.invalidate_pixels(view, table);
            self.cache_preferences = preferences;
            if let Some(worker) = &self.worker {
                worker.cache_preferences(preferences);
            }
        }
        let shown = view.get_section() == 2 && view.get_settings_category() == 0;
        if shown
            && !self.cache_settings_visible
            && let Some(worker) = &self.worker
        {
            worker.refresh_cache_size();
        }
        self.cache_settings_visible = shown;
        if let Some(worker) = &self.worker {
            super::notification_root::thumbnail_fill(view, worker.background_fill());
            let status = worker.cache_status();
            let clear = self.cache_pending == Some(status.clear_completed);
            if clear {
                self.cache_pending = None;
            }
            view.set_thumbnail_cache_busy(self.cache_pending.is_some());
            if self
                .cache_status_key
                .as_ref()
                .is_some_and(|old| old.bytes == status.bytes && old.message == status.message && old.clear_completed == status.clear_completed)
            {
                return;
            }
            let storage_changed = self.cache_status_key.as_ref().is_none_or(|old| old.message != status.message);
            self.cache_status_key = Some(status.clone());
            let size = status.bytes.map_or_else(
                || {
                    if self.cache_storage_admitted && status.message.is_none() {
                        "Scanning…".to_string()
                    } else {
                        "Unavailable".to_string()
                    }
                },
                |bytes| {
                    format!(
                        "{:.2} MiB ({} bytes)",
                        bytes as f64 / (1024.0 * 1024.0),
                        bytes
                    )
                },
            );
            if view.get_thumbnail_cache_size() != size {
                view.set_thumbnail_cache_size(size.into());
            }
            let message = status.message.as_deref().or_else(|| {
                (!self.cache_storage_admitted).then_some(
                    "Thumbnail cache storage is unavailable. Normal artwork loading remains active."
                )
            });
            use super::notifications::{Owner, Severity};
            let clear_result = status.clear_result.as_ref().filter(|_| clear);
            if let Some(result) = clear_result {
                let (severity, text) = match result {
                    Ok(()) => (Severity::Info, "Cached thumbnails deleted. New demand can regenerate them."),
                    Err(error) => (Severity::Error, error.as_str()),
                };
                view.set_thumbnail_cache_message(text.into());
                super::notification_root::setting_result(view, Owner::ThumbnailSettings, severity, text);
            }
            if storage_changed {
                if let Some(message) = message {
                    if clear_result.and_then(|result| result.as_ref().err()).map(String::as_str) != Some(message) {
                        view.set_thumbnail_cache_message(message.into());
                        super::notification_root::setting_result(view, Owner::ThumbnailStorage, Severity::Error, message);
                    }
                } else {
                    super::notification_root::resolve_callback(view, Owner::ThumbnailStorage);
                }
            }
        }
    }
    pub fn clear_cached_thumbnails(&mut self, view: &MainWindow, table: &Binding) {
        if self.closed || !self.cache_attached || self.cache_pending.is_some() {
            return;
        }
        let Some(serial) = self.cache_serial.checked_add(1) else {
            return;
        };
        self.cache_serial = serial;
        self.invalidate_pixels(view, table);
        self.cache_pending = Some(serial);
        view.set_thumbnail_cache_busy(true);
        if let Some(worker) = &self.worker {
            worker.clear_cache(serial);
        }
    }
    /// Event loop is gone and the original Application/import owners have joined.
    pub fn seal_cache_after_owner_retirement(&mut self) -> std::io::Result<()> {
        if let Some(cache) = self.shutdown.as_mut().and_then(|s| s.disk_cache.take()) {
            cache.seal(
                self.generation_clock
                    .as_ref()
                    .map_or(self.generation, |c| c.current()),
            )?;
        }
        Ok(())
    }
    pub fn rebind(&mut self, stamp: Option<ScopeStamp>) {
        self.retire();
        self.bound_scope = stamp;
        if let Some(binding) = &self.scope {
            binding.replace(stamp.map(|s| s.token));
        }
    }
    pub fn demand(
        &mut self,
        view: &MainWindow,
        table: &Binding,
        physical_edge: u32,
    ) -> Result<(), &'static str> {
        if self.closed {
            return Err("Artwork session is closed");
        }
        self.physical_edge = physical_edge;
        if self.window_suspended {
            self.retry = true;
            return Ok(());
        }
        let Some(scope) = table.live.get() else {
            self.retire_presentation(view, table);
            return Ok(());
        };
        if table.visible.borrow().is_empty() {
            self.retire_presentation(view, table);
            return Ok(());
        }
        // Geometry suppresses new work, never the original completion/retirement
        // owners. Keep the admitted demand, last active edge and retry intent.
        if !view.get_track_viewport_active() {
            self.retry = true;
            return Ok(());
        }
        let tracks: Vec<_> = table.visible.borrow().iter().map(|r| r.track).collect();
        let Some(edge) = sampling_edge_retiring(
            physical_edge.min(u32::from(self.cache_preferences.maximum_edge)),
            tracks.len(),
            self.pool.retiring_bytes() + self.card_pool.retiring_bytes(),
            self.card_allowance + self.cache_metadata_charge(),
        ) else {
            // This request has no charged worker payload yet. Retain intent
            // without materializing another track list on every service turn.
            self.retry = true;
            self.sampling_wait = Some(self.sampling_capacity());
            // Intent is accepted even though no worker payload fits yet.
            // Acknowledge it so unchanged frontend geometry is not resubmitted.
            return Ok(());
        };
        self.sampling_wait = None;
        self.epoch = self
            .epoch
            .checked_add(1)
            .ok_or("Artwork demand identity exhausted")?;
        let demand = Demand {
            view: ViewStamp {
                library_revision: scope.library_revision,
                content_revision: scope.content_revision(),
                table_scope: scope.token.table_scope(),
                demand_epoch: self.epoch,
            },
            tracks,
            edge,
        };
        let worker = self
            .worker
            .as_ref()
            .ok_or("Artwork worker is unavailable")?;
        let retain_visible = self.demand.as_ref().is_some_and(|previous| {
            previous.view.table_scope == demand.view.table_scope
                && previous.view.library_revision == demand.view.library_revision
                && previous.view.content_revision == demand.view.content_revision
                && previous.edge == demand.edge
        });
        let payload = match worker.demand_visible(demand, Some(&self.pool), |track| {
            retain_visible && table.has_visible_artwork(track)
        }) {
            Ok(payload) => payload,
            Err(error) => {
                self.retry = true;
                return Err(error);
            }
        };
        self.pool.set_visible_payload(&payload);
        self.demand = Some(payload);
        self.retry = false;
        Ok(())
    }
    fn sampling_capacity(&self) -> (u64, u64, usize) {
        (
            self.pool.release_serial(),
            self.card_pool.release_serial(),
            self.card_allowance,
        )
    }
    /// Reconcile from the same application snapshot as current title/artist.
    pub fn current(
        &mut self,
        view: &MainWindow,
        table: &Binding,
        snapshot: &kouphonic::application::ApplicationSnapshot,
    ) {
        if self.closed {
            return;
        }
        let preferences = kouphonic::settings::ArtworkPreferences {
            maximum_edge: view.get_artwork_card_edge().clamp(128, 1024) as u16,
        };
        if self.card_preferences != preferences {
            // Retire both lanes under the existing shared budget. Old demands,
            // tickets and renderer copies keep their charge until real release.
            self.invalidate_pixels(view, table);
            self.card_preferences = preferences;
        }
        if self
            .generation_clock
            .as_ref()
            .is_some_and(|c| c.current() != snapshot.artwork_generation)
        {
            self.invalidate_pixels(view, table);
            return;
        }
        if self.generation != snapshot.artwork_generation {
            self.generation = snapshot.artwork_generation;
            table.clear_all_artwork(view);
            view.set_current_artwork(slint::Image::default());
            self.pool.retire();
            self.card_pool.retire();
            self.demand = None;
            self.card_demand = None;
            self.card_allowance = 0;
            self.card_pressure_edge = None;
            self.retry = true;
            self.card_retry = true;
            if let Some(worker) = &self.worker {
                worker.generation(self.generation);
            }
        }
        if self.card_target != snapshot.artwork_target {
            let same_pixels = self
                .card_target
                .as_ref()
                .zip(snapshot.artwork_target.as_ref())
                .is_some_and(|(a, b)| a.source == b.source);
            self.card_pool.cancel_pending();
            self.card_demand = None;
            if let Some(worker) = &self.worker {
                worker.retire_card();
            }
            if !same_pixels {
                view.set_current_artwork(slint::Image::default());
                if snapshot.artwork_target.is_some()
                    && !self.window_suspended
                    && view.get_content_view()
                {
                    self.card_pool.retire_for_card_replacement();
                } else {
                    self.card_pool.retire();
                }
                self.card_allowance = 0;
                self.card_pressure_edge = None;
                self.retry = true;
            }
            self.card_target = snapshot.artwork_target.clone();
            if let Some(scope) = &self.scope {
                scope.card(self.card_target.as_deref().cloned());
            }
            self.card_retry = self.card_target.is_some();
        }
        if self.card_target.is_none() {
            self.card_retry = false;
        }
        if self.card_retry
            && !self.window_suspended
            && !self.waiting_releases
            && view.get_content_view()
        {
            self.demand_card();
        }
    }
    fn demand_card(&mut self) {
        let edge = super::library_intent::table_artwork::card_sampling_edge(
            self.card_pressure_edge.unwrap_or(u32::from(self.card_preferences.maximum_edge)),
            self.cache_metadata_charge(),
        );
        let Some(track) = self.card_target.as_ref().map(|t| t.track) else {
            return;
        };
        let Some(worker) = &self.worker else {
            return;
        };
        if self.card_allowance == 0 {
            // Reserve only for an actual unknown card request. Once decoded,
            // shrink to its real sampled representation; absence reserves zero.
            self.card_allowance = super::library_intent::table_artwork::card_retained_bytes(edge, edge)
                .expect("bounded card representation");
            self.retry = true;
        }
        let Some(epoch) = self.card_epoch.checked_add(1) else {
            return;
        };
        self.card_epoch = epoch;
        let demand = Demand {
            view: ViewStamp {
                library_revision: self.generation,
                content_revision: 0,
                table_scope: 0,
                demand_epoch: epoch,
            },
            tracks: vec![track],
            edge,
        };
        if let Ok(payload) = worker.demand_reusing(demand, Some(&self.card_pool)) {
            self.card_pool.set_visible_payload(&payload);
            self.card_demand = Some(payload);
            self.card_retry = false;
        }
    }
    fn invalidate_pixels(&mut self, view: &MainWindow, table: &Binding) {
        table.clear_all_artwork(view);
        view.set_current_artwork(slint::Image::default());
        self.pool.retire();
        self.card_pool.retire();
        self.demand = None;
        self.card_demand = None;
        self.card_allowance = 0;
        self.card_pressure_edge = None;
        self.retry = true;
        self.card_retry = self.card_target.is_some();
        if let Some(worker) = &self.worker {
            worker.retire();
            worker.retire_card();
        }
    }
    /// Existing composition turns service release even when a table is hidden.
    pub fn tick(&mut self, view: &MainWindow, table: &Binding) {
        #[cfg(test)]
        if self.hold_presentation {
            return;
        }
        if self.closed {
            return;
        }
        if self
            .generation_clock
            .as_ref()
            .is_some_and(|c| c.current() != self.generation)
        {
            self.invalidate_pixels(view, table);
            return;
        }
        self.pool.sweep();
        if view.get_content_view() {
            self.card_pool.sweep();
        } else {
            self.card_pool.finish_card_replacement();
        }
        // Continue actual release accounting while hidden. No source lookup,
        // decode, presentation copy or stale completion may be admitted here.
        if self.window_suspended {
            return;
        }
        if self
            .sampling_wait
            .is_some_and(|capacity| capacity != self.sampling_capacity())
        {
            self.sampling_wait = None;
        }
        let releases = (self.pool.release_serial(), self.card_pool.release_serial());
        let released = releases != self.releases;
        if released {
            self.releases = releases;
            if self.card_pressure_edge.take().is_some() {
                self.card_retry = self.card_target.is_some();
                self.card_allowance = 0;
            }
            if let Some(demand) = &self.demand {
                let edge = sampling_edge_retiring(
                    self.physical_edge
                        .min(u32::from(self.cache_preferences.maximum_edge)),
                    demand.tracks.len(),
                    self.pool.retiring_bytes() + self.card_pool.retiring_bytes(),
                    self.card_allowance + self.cache_metadata_charge(),
                );
                self.retry |= edge.is_some_and(|edge| edge != demand.edge);
            }
        }
        if self.waiting_releases {
            let held = self.pool.retiring_bytes() + self.card_pool.retiring_bytes();
            // The unknown square allowance may exceed the real source sample.
            // Permit one fresh admission after actual last-owner release; Core
            // still charges the real pixels/copy before either allocation. A
            // refused retry waits for another release instead of polling work.
            if held + self.card_allowance + 65536 > kouphonic::metadata::artwork::RETAINED_BYTES
                && !released {
                return;
            }
            self.waiting_releases = false;
        }
        if self.card_retry && view.get_content_view() {
            self.demand_card();
        }
        self.tick_consumer(view, table, true);
        self.tick_consumer(view, table, false);
        if self.pool.take_blocked() | self.card_pool.take_blocked() {
            let failed_edge = self.card_demand.as_ref().map(|d| d.edge);
            // Release a held result before requesting table reclamation: the
            // single worker must never await UI bytes behind its own decision.
            self.pool.cancel_pending();
            self.card_pool.cancel_pending();
            table.clear_all_artwork(view);
            view.set_current_artwork(slint::Image::default());
            self.pool.retire();
            self.card_pool.retire();
            self.demand = None;
            self.card_demand = None;
            if let Some(worker) = &self.worker {
                worker.retire();
                worker.retire_card();
            }
            self.retry = true;
            self.card_retry = self.card_target.is_some();
            self.waiting_releases = true;
            if self.card_target.is_some()
                && let Some(edge) = super::library_intent::table_artwork::card_sampling_edge_retiring(
                    u32::from(self.card_preferences.maximum_edge), self.cache_metadata_charge(),
                    self.pool.retiring_bytes() + self.card_pool.retiring_bytes(),
                )
                && edge < failed_edge.unwrap_or(u32::from(self.card_preferences.maximum_edge)) {
                // An actual admission refusal permits one smaller request while
                // original held renderers remain charged. Retry full quality on
                // their next real release, without another user/viewport event.
                self.card_pressure_edge = Some(edge);
                self.card_allowance = 0;
                self.waiting_releases = false;
            }
            return;
        }
        if self.retry
            && self.sampling_wait.is_none()
            && view.get_track_viewport_active()
            && !self.pool.has_pending()
            && self.worker.as_ref().is_some_and(|w| !w.has_result())
        {
            let _ = self.demand(view, table, self.physical_edge.max(1));
        }
    }
    fn tick_consumer(&mut self, view: &MainWindow, table: &Binding, card: bool) {
        let Some(worker) = &self.worker else {
            return;
        };
        let demand = if card {
            &self.card_demand
        } else {
            &self.demand
        };
        let Some(demand) = demand else {
            return;
        };
        let pool = if card {
            &mut self.card_pool
        } else {
            &mut self.pool
        };
        if let Some(stamp) = pool.retirement_request() {
            if card {
                view.set_current_artwork(slint::Image::default());
            } else {
                table.clear_artwork(view, stamp);
            }
        }
        let publication = if pool.has_pending() {
            pool.progress(worker)
        } else if let Some(completion) = worker.poll(demand.view) {
            match pool.offer(worker, completion) {
                Ok(p) => p,
                Err(completion) => {
                    match completion {
                        Completion::ResourceBusy(_) => {
                            pool.admission_failed();
                        }
                        Completion::AuthorityError(_, error) => {
                            if card {
                                pool.finish_card_replacement();
                            }
                            super::notification_root::report(
                                view,
                                super::notifications::Owner::Artwork,
                                &error,
                            );
                        }
                        Completion::Closed(_) => {
                            if card {
                                pool.finish_card_replacement();
                            }
                            super::notification_root::report(
                                view,
                                super::notifications::Owner::Artwork,
                                "Artwork SQL authority closed.",
                            );
                        }
                        Completion::Ready { image, .. }
                            if matches!(image.outcome, Outcome::Terminal(_)) =>
                        {
                            if card {
                                view.set_current_artwork(slint::Image::default());
                                pool.retire();
                                if self.card_allowance != 0 {
                                    self.card_allowance = 0;
                                    self.retry = true;
                                }
                            } else {
                                table.clear_artwork(view, image.stamp);
                            }
                        }
                        Completion::Unavailable(stamp) => {
                            if card {
                                view.set_current_artwork(slint::Image::default());
                                pool.retire();
                                if self.card_allowance != 0 {
                                    self.card_allowance = 0;
                                    self.retry = true;
                                }
                            } else {
                                table.clear_artwork(view, stamp);
                            }
                        }
                        Completion::Reuse { .. } => {
                            if card {
                                self.card_retry = true;
                            } else {
                                self.retry = true;
                            }
                        }
                        _ => {}
                    }
                    None
                }
            }
        } else {
            None
        };
        if let Some(publication) = publication {
            let stamp = publication.stamp();
            if demand.view.track(stamp.track_id) == stamp
                && (card || table.stamp_current(stamp))
                && self
                    .generation_clock
                    .as_ref()
                    .is_none_or(|c| c.current() == self.generation)
            {
                if card {
                    let size = publication.image().size();
                    let actual = super::library_intent::table_artwork::card_retained_bytes(size.width, size.height)
                        .expect("bounded card representation");
                    if self.card_allowance != actual {
                        self.card_allowance = actual;
                        self.retry = true;
                    }
                }
                publication.commit(|stamp, image| {
                    if card {
                        view.set_current_artwork(image);
                    } else {
                        table.publish_artwork(view, stamp, image);
                    }
                });
                view.window().request_redraw();
            }
        }
        if let Some(stamp) = pool.retirement_request() {
            if card {
                view.set_current_artwork(slint::Image::default());
            } else {
                table.clear_artwork(view, stamp);
            }
        }
    }
    pub fn retire(&mut self) {
        self.pool.retire();
        // Release the session's demand before the worker's cancellation wake.
        // Its next idle sweep must see only actual outstanding worker owners.
        self.demand = None;
        if let Some(worker) = &self.worker {
            worker.retire();
        }
        self.retry = false;
        self.sampling_wait = None;
        self.suspended = None;
    }
    /// Clear attached cell image owners before retiring demand/pool owners.
    /// Artwork retirement must never retire the table's SQL selection scope.
    pub fn retire_presentation(&mut self, view: &MainWindow, table: &Binding) {
        table.clear_all_artwork(view);
        self.retire();
    }
    /// Start on UI, join the real worker off UI while SQL remains serviceable.
    pub fn begin_close(&mut self) -> std::io::Result<()> {
        if self.cleanup_started {
            return Ok(());
        }
        self.cleanup_started = true;
        self.closed = true;
        self.retire();
        self.card_pool.retire();
        self.card_demand = None;
        if let Some(worker) = &self.worker {
            worker.retire_card();
            worker.media_cover(None);
        }
        self.card_target = None;
        if let Some(scope) = &self.scope {
            scope.card(None);
        }
        if let Some(scope) = &self.scope {
            scope.replace(None);
        }
        self.bound_scope = None;
        self.start_cleanup()
    }
    fn start_cleanup(&mut self) -> std::io::Result<()> {
        if self.join.is_some() {
            return Ok(());
        }
        self.cleanup_failed = false;
        if let Some(worker) = self.worker.take() {
            // Spawn failure retains the original worker in this owner. A small
            // channel transfers it only after the cleanup thread exists.
            let (send, receive) = std::sync::mpsc::sync_channel::<ArtworkWorker>(1);
            let spawn = || {
                std::thread::Builder::new()
                    .name("artwork-cleanup".into())
                    .spawn(move || receive.recv().expect("original artwork owner").shutdown())
            };
            #[cfg(test)]
            let result = if self.cleanup_spawn_failures > 0 {
                self.cleanup_spawn_failures -= 1;
                Err(std::io::Error::other(
                    "Injected artwork cleanup spawn failure.",
                ))
            } else {
                spawn()
            };
            #[cfg(not(test))]
            let result = spawn();
            match result {
                Ok(join) => {
                    self.join = Some(join);
                    if let Err(error) = send.send(worker) {
                        self.worker = Some(error.0);
                        return self.cleanup_failure(std::io::Error::other(
                            "Artwork cleanup owner unavailable.",
                        ));
                    }
                }
                Err(error) => {
                    self.worker = Some(worker);
                    return self.cleanup_failure(error);
                }
            }
        }
        Ok(())
    }
    fn cleanup_failure(&mut self, error: std::io::Error) -> std::io::Result<()> {
        self.cleanup_error = Some(error.to_string().chars().take(2048).collect());
        self.cleanup_failed = true;
        self.cleanup_recovery.failed();
        Err(error)
    }
    pub fn cleanup_error(&self) -> Option<&str> {
        self.cleanup_error.as_deref()
    }
    /// The original retained worker can retry cleanup-thread startup, including
    /// after SQL loss. This never permits demand, SQL reopen or pool replacement.
    pub fn can_retry_cleanup(&self) -> bool {
        self.closed && self.cleanup_failed && self.worker.is_some() && self.join.is_none()
    }
    /// Call outside the coordinator's one-shot begin_close guard. SQL loss does
    /// not prevent cancelling/joining this worker; its cancellation wakes SQL.
    pub fn terminal_wakeup(&mut self, wake: TerminalWake) -> TerminalDisposition {
        if wake == TerminalWake::SqlUnavailable {
            // Worker cleanup is independent from SQL token retirement. It must
            // still join normally; never transfer SQL-unavailable into its gate.
            return self.cleanup_recovery.disposition();
        }
        if self.cleanup_recovery.admit(wake, self.can_retry_cleanup()) {
            let _ = self.start_cleanup();
        }
        self.cleanup_recovery.disposition()
    }
    pub fn terminal_disposition(&self) -> TerminalDisposition {
        self.cleanup_recovery.disposition()
    }
    pub fn poll_join(&mut self) -> Result<bool, &'static str> {
        if self.join.as_ref().is_some_and(|j| !j.is_finished()) {
            return Ok(false);
        }
        if let Some(join) = self.join.take() {
            match join.join() {
                Ok(shutdown) => self.shutdown = Some(shutdown),
                Err(_) => {
                    self.cleanup_error = Some("Artwork cleanup owner panicked.".into());
                    self.cleanup_recovery.preserve();
                    return Err("Artwork cleanup owner panicked.");
                }
            }
        }
        Ok(self.worker.is_none()
            && self.cleanup_recovery.disposition() != TerminalDisposition::PreservedFailure)
    }
    /// Only after the full component/model/renderer owner graph is destroyed.
    /// False keeps this same pool and its leases alive; replacement is forbidden.
    pub fn finish_renderer_retirement(&mut self) -> bool {
        self.closed
            && self.worker.is_none()
            && self.join.is_none()
            && self.cleanup_recovery.disposition() != TerminalDisposition::PreservedFailure
            && self.pool.try_shutdown()
            && self.card_pool.try_shutdown()
    }
    fn cache_metadata_charge(&self) -> usize {
        let disk = if self.cache_storage_admitted {
            kouphonic::metadata::artwork::disk_cache::METADATA_BYTES + 512
        } else {
            0
        };
        disk + kouphonic::metadata::artwork::background::METADATA_BYTES + 512
    }
}

#[cfg(test)]
library_fixture_tests! {
    #[path = "../../dev/tests/artwork_card_session.rs"]
    mod card_tests;
    #[path = "../../dev/tests/artwork_session_terminal.rs"]
    mod terminal_cleanup_tests;
}
