//! Bounded source presentation and owner-issued confirmation identities.
use super::*;
use crate::worker::{SourceId, SourcePage, SourceResponse, SourceResult};

pub const IMPORT_BUSY_MESSAGE: &str = "An import, metadata reread or source removal is still active or retiring. Cancel the active job explicitly or wait for it to finish, then try again.";

#[derive(Clone, Debug)]
pub struct SourceConfirmation {
    pub token: u64,
    pub id: SourceId,
    pub path: Arc<str>,
    pub(super) revision: u64,
    pub(super) page_request: u64,
    pub(super) catalog: Option<crate::source_viewport::Catalog>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceRemovalProgress {
    Removing(u64),
    Completed { request: u64, deleted_tracks: u64 },
    Failed(u64),
}

#[derive(Clone, Debug)]
pub struct SourcePresentation {
    /// Test-only original-owner processing witness for read-only list attempts.
    #[cfg(test)]
    pub(super) list_attempts: u64,
    /// One bounded highlight observation; never playback authority.
    pub(super) selection_check: Option<TrackId>,
    pub data_revision: u64,
    pub authorities: Vec<(crate::source_viewport::Fetch, Vec<i64>)>,
    pub anchor: Option<crate::source_viewport::Cursor>,
    pub catalog: Option<crate::source_viewport::Catalog>,
    pub windows: Vec<Arc<crate::worker::SourceWindow>>,
    pub window_failed: Option<u64>,
    pub page: Option<Arc<SourcePage>>,
    pub page_request: u64,
    pub pending: bool,
    pub removing: bool,
    pub removal_progress: Option<SourceRemovalProgress>,
    pub confirmation: Option<SourceConfirmation>,
    pub message: Arc<str>,
}
impl Default for SourcePresentation {
    fn default() -> Self {
        Self {
            #[cfg(test)]
            list_attempts: 0,
            selection_check: None,
            data_revision: 0,
            authorities: Vec::new(),
            anchor: None,
            catalog: None,
            windows: Vec::new(),
            window_failed: None,
            page: None,
            page_request: 0,
            pending: false,
            removing: false,
            removal_progress: None,
            confirmation: None,
            message: "Registered sources have not loaded yet.".into(),
        }
    }
}
pub(super) enum PendingMaintenance {
    Membership { request: u64, track: TrackId },
    Catalog {
        request: u64,
    },
    Window {
        request: u64,
        serial: u64,
    },
    List {
        request: u64,
        after: i64,
    },
    Remove {
        request: u64,
        id: SourceId,
        watched: Option<TrackId>,
        selected: Option<TrackId>,
    },
}
impl Owner {
    pub(super) fn window_source_removal(
        &mut self,
        action: crate::source_viewport::Action,
        path: String,
    ) {
        if self.view.sources.removing
            || path.len() > 16 * 1024
            || self.view.sources.catalog != Some(action.catalog)
            || !self.view.sources.authorities.iter().any(|(fetch, ids)| {
                fetch.serial == action.request
                    && fetch.catalog == action.catalog
                    && ids.contains(&action.id)
            })
        {
            return;
        }
        let Ok(id) = SourceId::new(action.id) else {
            return;
        };
        let token = self.next_request();
        self.view.sources.confirmation = Some(SourceConfirmation {
            token,
            id,
            path: path.into(),
            revision: self.library.database_generation(),
            page_request: action.request,
            catalog: Some(action.catalog),
        });
    }
    pub(super) fn source_window(&mut self, window: crate::source_viewport::Request) {
        let serial = window.fetch.serial;
        if self.maintenance.is_some() {
            if self.source_window_waiting.is_none() {
                self.source_window_waiting = Some(window);
                self.view.sources.pending = true;
            } else {
                self.view.sources.window_failed = Some(serial);
            }
            return;
        }
        let request = self.next_request();
        match self.library.try_source_window(window, request) {
            Ok(()) => {
                self.maintenance = Some(PendingMaintenance::Window { request, serial });
                self.view.sources.window_failed = None;
                self.view.sources.pending = true;
            }
            Err(e) => {
                self.view.sources.window_failed = Some(serial);
                self.source_admission_error(e);
            }
        }
    }
    pub(super) fn source_catalog(&mut self) {
        if self.maintenance.is_some() {
            return;
        }
        if let Some(track) = self.view.sources.selection_check {
            if self.view.selected != Some(track) {
                self.view.sources.selection_check = None;
            } else {
                let request = self.next_request();
                match self.library.try_source_membership(track, request) {
                    Ok(()) => {
                        self.maintenance = Some(PendingMaintenance::Membership { request, track });
                        self.view.sources.pending = true;
                    }
                    Err(error) => self.source_admission_error(error),
                }
                return;
            }
        }
        let request = self.next_request();
        let anchor = self
            .view
            .sources
            .authorities
            .last()
            .and_then(|(_, ids)| ids.first())
            .copied();
        match self.library.try_source_catalog(request, anchor) {
            Ok(()) => {
                self.maintenance = Some(PendingMaintenance::Catalog { request });
                self.sources_dirty = false;
            }
            Err(e) => self.source_admission_error(e),
        }
    }
    pub(super) fn list_sources(&mut self, after: i64) {
        #[cfg(test)]
        { self.view.sources.list_attempts += 1; }
        if self.maintenance.is_some() {
            return;
        }
        self.view.sources.confirmation = None;
        let request = self.next_request();
        match self.library.try_list_sources(after, request) {
            Ok(()) => {
                self.maintenance = Some(PendingMaintenance::List { request, after });
                self.sources_dirty = false;
                self.view.sources.pending = true;
                self.view.sources.message = "Loading registered sources…".into();
            }
            Err(error) => self.source_admission_error(error),
        }
    }
    pub(super) fn request_source_removal(&mut self, id: SourceId, page_request: u64) {
        if self.maintenance.is_some() {
            return;
        }
        if let Some(path) = self
            .view
            .sources
            .windows
            .iter()
            .find(|w| {
                w.request.fetch.serial == page_request
                    && Some(w.request.fetch.catalog) == self.view.sources.catalog
            })
            .and_then(|w| w.rows.iter().find(|r| r.id == id.get()))
            .map(|r| Arc::from(r.path.as_str()))
        {
            let token = self.next_request();
            self.view.sources.confirmation = Some(SourceConfirmation {
                token,
                id,
                path,
                revision: self.library.database_generation(),
                page_request,
                catalog: self.view.sources.catalog,
            });
            return;
        }
        let Some(page) = self.view.sources.page.as_ref().filter(|page| {
            page.db_generation == self.library.database_generation()
                && page_request == self.view.sources.page_request
        }) else {
            self.view.sources.message =
                "The source list changed. Refresh it before removing a source.".into();
            return;
        };
        let Some(row) = page.sources.iter().find(|row| row.id == id) else {
            return;
        };
        let path = Arc::from(row.path.as_str());
        let revision = page.db_generation;
        let token = self.next_request();
        self.view.sources.confirmation = Some(SourceConfirmation {
            token,
            id,
            path,
            revision,
            page_request,
            catalog: None,
        });
    }
    pub(super) fn cancel_source_removal(&mut self, token: u64) {
        if self
            .view
            .sources
            .confirmation
            .as_ref()
            .is_some_and(|c| c.token == token)
        {
            self.view.sources.confirmation = None;
        }
    }
    pub(super) fn confirm_source_removal(&mut self, token: u64) {
        let Some(confirmation) = self
            .view
            .sources
            .confirmation
            .clone()
            .filter(|c| c.token == token)
        else {
            return;
        };
        if self.maintenance.is_some() {
            self.source_confirm_waiting = Some(token);
            return;
        }
        if if let Some(catalog) = confirmation.catalog {
            self.view.sources.catalog != Some(catalog)
        } else {
            confirmation.revision != self.library.database_generation()
                || confirmation.page_request != self.view.sources.page_request
        } {
            self.view.sources.confirmation = None;
            self.view.sources.message =
                "The source list changed. Review the source again before removing it.".into();
            return;
        }
        let request = self.next_request();
        let watched = self.view.playing;
        let selected = self.view.selected;
        match self.library.try_remove_source_captured(
            confirmation.id,
            watched,
            request,
            confirmation.catalog,
        ) {
            Ok(()) => {
                // Admission owns this request, not a transport disposition.
                // The original SQL owner fences relevant membership before
                // publication; an unrelated removal keeps A/B and their jobs.
                self.maintenance = Some(PendingMaintenance::Remove {
                    request,
                    id: confirmation.id,
                    watched,
                    selected,
                });
                self.view.sources.pending = true;
                self.view.sources.removing = true;
                self.view.sources.removal_progress = Some(SourceRemovalProgress::Removing(request));
                self.view.sources.confirmation = None;
                self.view.sources.message =
                    "Removing registration; waiting for the library commit…".into();
            }
            Err(error) => {
                // Application admission already consumed this confirmation's
                // UI attempt. Retire it on worker rejection so the modal can
                // close; any retry must capture a fresh source/token authority.
                self.view.sources.confirmation = None;
                self.source_admission_error(error);
                self.fail(&self.view.sources.message.clone());
            }
        }
    }
    fn source_admission_error(&mut self, error: Admission) {
        self.view.sources.message = if error == Admission::ImportBusy {
            IMPORT_BUSY_MESSAGE.into()
        } else {
            bounded_error(&format!(
                "Source request was not accepted: {error:?}. Refresh and try again."
            ))
        };
    }
    pub(super) fn source_result(&mut self, reply: SourceResult) {
        let Some(pending) = self.maintenance.as_ref() else {
            return;
        };
        let request = match pending {
            PendingMaintenance::Membership { request, .. } => *request,
            PendingMaintenance::Catalog { request }
            | PendingMaintenance::Window { request, .. } => *request,
            PendingMaintenance::List { request, .. }
            | PendingMaintenance::Remove { request, .. } => *request,
        };
        if reply.request_id != request {
            return;
        }
        let pending = self.maintenance.take().unwrap();
        self.view.sources.pending = false;
        self.view.sources.removing = false;
        match (pending, reply.result) {
            (PendingMaintenance::Membership { track, .. }, Ok(SourceResponse::Membership(proof)))
                if proof.track == track =>
            {
                if self.view.sources.selection_check == Some(track) {
                    if self.view.selected != Some(track) {
                        self.view.sources.selection_check = None;
                    } else if proof.db_generation == self.library.database_generation() {
                        if !proof.available {
                            self.view.selected = None;
                            self.selected_query = None;
                            self.view.row_ack = None;
                        }
                        self.view.sources.selection_check = None;
                    }
                    // Stale read-only observations retain only the same scalar
                    // identity for a fresh query; never replay source removal.
                    self.sources_dirty = true;
                }
            }
            (PendingMaintenance::Membership { track, .. }, Err(error)) => {
                if self.view.sources.selection_check == Some(track) {
                    self.view.sources.selection_check = None;
                }
                self.sources_dirty = true;
                self.view.sources.message = bounded_error(&format!("Selection membership check failed: {error}"));
                self.fail(&format!("Selection membership check failed: {error}"));
            }
            (
                PendingMaintenance::Catalog { .. },
                Ok(SourceResponse::Catalog(catalog, anchor, data_revision)),
            ) => {
                if self.view.sources.catalog != Some(catalog) {
                    self.view.sources.windows.clear();
                    self.view.sources.authorities.clear();
                    self.view.sources.confirmation = None;
                }
                self.view.sources.catalog = Some(catalog);
                self.view.sources.data_revision = data_revision;
                self.view.sources.anchor = anchor;
                self.view.sources.message = format!(
                    "{} registered sources. Status is the last scan result.",
                    catalog.count
                )
                .into();
            }
            (PendingMaintenance::Window { serial, .. }, Ok(SourceResponse::Window(window)))
                if window.request.fetch.serial == serial =>
            {
                if self.view.sources.catalog == Some(window.request.fetch.catalog) {
                    self.view.sources.data_revision =
                        self.view.sources.data_revision.max(window.data_revision);
                    if self.view.sources.authorities.len() == 2 {
                        self.view.sources.authorities.remove(0);
                    }
                    self.view.sources.authorities.push((
                        window.request.fetch,
                        window.rows.iter().map(|r| r.id).collect(),
                    ));
                    if self.view.sources.windows.len() == 2 {
                        self.view.sources.windows.remove(0);
                    }
                    self.view.sources.windows.push(Arc::new(window));
                } else {
                    self.view.sources.window_failed = Some(serial);
                    self.sources_dirty = true;
                }
            }
            (PendingMaintenance::Window { serial, .. }, Err(e)) => {
                self.view.sources.window_failed = Some(serial);
                self.sources_dirty = true;
                self.view.sources.message = bounded_error(&format!("Source window failed: {e}"));
            }
            (PendingMaintenance::List { after, .. }, Ok(SourceResponse::Page(page)))
                if page.after_id == after
                    && page.db_generation == self.library.database_generation() =>
            {
                self.view.sources.page_request = request;
                self.view.sources.message = format!(
                    "{} registered sources on this page. Status is the last scan result.",
                    page.sources.len()
                )
                .into();
                self.view.sources.page = Some(Arc::new(page));
            }
            (
                PendingMaintenance::Remove { id, watched, selected, .. },
                Ok(SourceResponse::Removed(removal)),
            ) if removal.id == id => {
                self.view.sources.removal_progress = Some(SourceRemovalProgress::Completed {
                    request,
                    deleted_tracks: removal.deleted_tracks,
                });
                self.refresh_playback_snapshot();
                let queue_owned = self.queue_source_catalog_changed();
                // Queue authenticates the actual current source/full stamp on
                // its original verification lane. The watched A at request
                // creation cannot decide a subsequently consumed B's fate.
                let retained = queue_owned || (removal.db_generation == self.library.database_generation()
                    && watched == self.view.playing && watched.is_some()
                    && removal.watched_track_available);
                if !retained {
                    self.retire();
                    // Drop the resumable pin immediately; actual output cleanup
                    // still follows its original owner's close/join protocol.
                    self.close_output();
                    self.view.playing = None;
                    self.view.playing_title = "Nothing playing".into();
                    self.view.playing_artist = "".into();
                    self.view.duration_frames = None;
                    self.view.sample_rate = 0;
                    self.frozen = None;
                }
                // Highlight and playback are distinct captured identities.
                // A fresh bounded SQL read checks the highlight after commit,
                // including when the original removal receipt is already old.
                self.view.sources.selection_check = selected.filter(|track| self.view.selected == Some(*track));
                self.view.row_ack = None;
                self.view.database_generation = self.library.database_generation();
                self.view.page_offset = 0;
                self.viewport = None;
                self.refresh_page();
                self.view.sources.page = None;
                self.view.sources.page_request = 0;
                self.sources_dirty = true;
                self.view.sources.message = format!(
                    "{} {} unreferenced tracks removed. Music files were not deleted.",
                    if removal.existed {
                        "Source removed."
                    } else {
                        "Source was already absent."
                    },
                    removal.deleted_tracks
                )
                .into();
            }
            (_, Err(error)) => {
                if self.view.sources.removal_progress == Some(SourceRemovalProgress::Removing(request)) {
                    self.view.sources.removal_progress = Some(SourceRemovalProgress::Failed(request));
                }
                self.view.sources.message = bounded_error(&format!(
                    "Source request failed: {error}. Refresh and try again."
                ));
                self.fail(&format!("Source request failed: {error}"));
            }
            _ => {
                if self.view.sources.removal_progress == Some(SourceRemovalProgress::Removing(request)) {
                    self.view.sources.removal_progress = Some(SourceRemovalProgress::Failed(request));
                    self.fail("Source removal returned an unexpected result.");
                }
                self.sources_dirty = true;
                self.view.sources.message =
                    "The library changed while loading sources. Refreshing…".into();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{database::Database, test_support::Sandbox, worker::SourceKind};
    use std::time::Instant;

    fn source_reply(owner: &Owner) -> SourceResult {
        let started = Instant::now();
        loop {
            if let Some(reply) = owner.library.poll_source_result() { return reply; }
            assert!(started.elapsed() < Duration::from_secs(10), "original source worker reply");
            thread::yield_now();
        }
    }

    fn admit_and_process(owner: &mut Owner, app: &Application, token: u64) {
        assert_eq!(app.try_command(Command::ConfirmSourceRemoval { token }), Ok(()));
        let (action, command) = owner.shared.commands.lock().unwrap().pop_front().unwrap();
        assert!(matches!(command, Command::ConfirmSourceRemoval { token: captured } if captured == token));
        owner.process_command(action, command);
        owner.publish();
    }

    #[test]
    fn source_worker_rejection_after_application_admission_retires_confirmation_without_replay() {
        let sandbox = Sandbox::new("source-worker-rejection");
        let folder = sandbox.paths.root().join("Generated-音楽");
        std::fs::create_dir(&folder).unwrap();
        let sentinel = folder.join("preserved.sentinel");
        let original = b"read-only source sentinel";
        std::fs::write(&sentinel, original).unwrap();
        let db = Database::open(sandbox.paths.clone()).unwrap();
        let spelling = folder.to_string_lossy();
        let text = spelling.strip_prefix("\\\\?\\").unwrap_or(&spelling);
        let raw = text.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>();
        let key = crate::import_source::identify_directory(&folder).unwrap().path_key;
        let scan = db.begin_source(SourceKind::Folder, &key, &raw).unwrap();
        db.finish_source_status(scan, 1).unwrap();
        db.close().unwrap();

        let mut owner = super::super::tests::owner(&sandbox);
        let app = Application { shared: owner.shared.clone(), owner: Mutex::new((None, false)) };
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            owner.library.try_list_sources(0, 9001).unwrap();
            let SourceResponse::Page(page) = source_reply(&owner).result.unwrap() else { panic!("source page"); };
            assert_eq!(page.sources.len(), 1);
            let id = page.sources[0].id;
            owner.view.sources.page = Some(Arc::new(page));
            owner.view.sources.page_request = 9001;
            owner.request_source_removal(id, 9001);
            let token = owner.view.sources.confirmation.as_ref().unwrap().token;

            // A real, unconsumed read occupies the one-slot worker mailbox.
            // Application admission remains open and accepts the confirmation.
            owner.library.try_list_sources(0, 9002).unwrap();
            admit_and_process(&mut owner, &app, token);
            let rejected = app.snapshot().unwrap();
            assert!(rejected.sources.message.contains("QueueFull"));
            assert!(rejected.sources.confirmation.is_none(), "worker rejection must retire the latched confirmation");
            assert!(!rejected.sources.pending && !rejected.sources.removing);
            assert!(owner.maintenance.is_none() && owner.source_confirm_waiting.is_none());
            assert!(owner.playback.is_none());
            assert_eq!(std::fs::read(&sentinel).unwrap(), original);

            let held = source_reply(&owner);
            assert_eq!(held.request_id, 9002, "consume the original held read");
            let SourceResponse::Page(page) = held.result.unwrap() else { panic!("held source page"); };
            assert_eq!(page.sources.len(), 1, "rejection leaves membership unchanged");
            assert_eq!(page.sources[0].id, id);
            owner.view.sources.page = Some(Arc::new(page));
            owner.view.sources.page_request = 9002;
            owner.request_source_removal(id, 9002);
            let fresh = owner.view.sources.confirmation.as_ref().unwrap().token;
            assert_ne!(fresh, token);
            admit_and_process(&mut owner, &app, token);
            assert_eq!(owner.view.sources.confirmation.as_ref().unwrap().token, fresh, "retired token cannot consume a fresh confirmation");
            assert!(owner.maintenance.is_none());

            admit_and_process(&mut owner, &app, fresh);
            assert!(owner.view.sources.pending && owner.view.sources.removing);
            assert!(owner.view.sources.confirmation.is_none());
            owner.source_result(source_reply(&owner));
            assert!(!owner.view.sources.pending && !owner.view.sources.removing);
            owner.library.try_list_sources(0, 9003).unwrap();
            let SourceResponse::Page(page) = source_reply(&owner).result.unwrap() else { panic!("final source page"); };
            assert!(page.sources.is_empty(), "only explicit fresh confirmation removes the registration");
            assert_eq!(std::fs::read(&sentinel).unwrap(), original);
            assert!(folder.is_dir());
        }));
        app.request_close();
        owner.run();
        assert!(owner.view.shutdown_error.is_none(), "original owners must close and join");
        if let Err(error) = outcome { std::panic::resume_unwind(error); }
    }
}
