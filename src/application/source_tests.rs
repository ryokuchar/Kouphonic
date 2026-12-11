//! Integration regressions: real generated files, actual SQLite/import owners,
//! simulated output. No endpoint or personal library is used.
use super::*;
use crate::worker::{SourceId, SourceKind, SourceResponse, SourceResult};

#[path = "../../dev/tests/source_selection_retirement.rs"]
mod selection_retirement;

fn add_source(app: &Application, kind: SourceKind, path: &std::path::Path) -> ApplicationSnapshot {
    let before = app.snapshot().unwrap();
    let previous = before.import.request_id;
    command(app, || Command::ImportSource {
        kind,
        path: path.to_path_buf(),
    });
    // Imports refresh the current catalog, not the optional legacy source page.
    // Wait for the original importer and catalog ACK before explicitly listing.
    wait_view(app, |s| {
        s.import.request_id > previous
            && s.import.finished()
            && s.import.retired
            && !s.sources.pending
            && s.sources.catalog.is_some()
            && s.sources.catalog != before.sources.catalog
    });
    let listed = list(app, 0);
    assert_eq!(
        listed.sources.page.as_ref().unwrap().db_generation,
        listed.database_generation
    );
    listed
}
fn list(app: &Application, after: i64) -> ApplicationSnapshot {
    let previous = app.snapshot().unwrap().sources.page_request;
    let started = Instant::now();
    loop {
        let attempt = app.snapshot().unwrap().sources.list_attempts;
        command(app, || Command::ListSources { after });
        // The optional legacy list yields to a catalog in the one-slot source
        // lane. Retry this read only after an owner-processing fence proves it
        // neither reserved the lane nor published a new page. Never retry an
        // in-flight query or a destructive confirmation.
        let processed = wait_view(app, |s| s.sources.list_attempts > attempt);
        if processed.sources.pending || processed.sources.page_request > previous {
            break;
        }
        assert!(started.elapsed() < Duration::from_secs(10));
    }
    wait_view(app, |s| {
        s.sources.page_request > previous
            && !s.sources.pending
            && s.sources.page.as_ref().is_some_and(|p| p.after_id == after)
    })
}
fn confirm(app: &Application, view: &ApplicationSnapshot, id: SourceId) -> u64 {
    command(app, || Command::RequestSourceRemoval {
        id,
        page_request: view.sources.page_request,
    });
    wait_view(app, |s| {
        s.sources.confirmation.as_ref().is_some_and(|c| c.id == id)
    })
    .sources
    .confirmation
    .unwrap()
    .token
}
fn remove(app: &Application, view: &ApplicationSnapshot, id: SourceId) -> ApplicationSnapshot {
    let catalog = view.sources.catalog.unwrap();
    let token = confirm(app, view, id);
    command(app, || Command::ConfirmSourceRemoval { token });
    wait_view(app, |s| {
        !s.sources.pending
            && !s.sources.removing
            && s.sources.confirmation.is_none()
            && s.sources
                .catalog
                .is_some_and(|c| c != catalog && c.count + 1 == catalog.count)
    });
    let listed = list(app, 0);
    assert!(
        !listed
            .sources
            .page
            .as_ref()
            .unwrap()
            .sources
            .iter()
            .any(|r| r.id == id)
    );
    listed
}

#[test]
fn source_management_real_paging_cancel_and_stale_row_confirmation() {
    let sandbox = Sandbox::new("source-ui-paging");
    let simulation = Arc::new(Simulation::default());
    let app = application(&sandbox, &simulation);
    for index in 0..35 {
        let folder = sandbox.paths.root().join(format!("empty-{index:02}"));
        fs::create_dir(&folder).unwrap();
        add_source(&app, SourceKind::Folder, &folder);
    }
    let first = list(&app, 0);
    let page = first.sources.page.as_ref().unwrap();
    assert_eq!(page.sources.len(), 32);
    let id = page.sources[0].id;
    let token = confirm(&app, &first, id);
    command(&app, || Command::CancelSourceRemoval { token });
    wait_view(&app, |s| s.sources.confirmation.is_none());
    // A cancelled token never regains authority, including after pagination.
    command(&app, || Command::ConfirmSourceRemoval { token });
    let second = list(&app, page.next_after_id.unwrap());
    assert_eq!(second.sources.page.as_ref().unwrap().sources.len(), 3);
    assert!(
        second
            .sources
            .page
            .as_ref()
            .unwrap()
            .next_after_id
            .is_none()
    );
    command(&app, || Command::RequestSourceRemoval {
        id,
        page_request: first.sources.page_request,
    });
    let latest = list(&app, 0);
    assert!(
        latest
            .sources
            .page
            .as_ref()
            .unwrap()
            .sources
            .iter()
            .any(|s| s.id == id)
    );
    assert!(latest.sources.confirmation.is_none());
    assert!(simulation.attempts.lock().unwrap().is_empty());
    finish(app);
}

#[test]
fn source_management_real_union_active_and_paused_last_membership_stops_and_cannot_resume() {
    for paused in [false, true] {
        let sandbox = Sandbox::new("source-union-transport");
        neutral_transport_settings(&sandbox);
        let folder = sandbox.paths.root().join("music");
        fs::create_dir(&folder).unwrap();
        let file = folder.join("generated.wav");
        wave(&file, "Generated union", 48_000, 2, 48_000);
        let original = fs::read(&file).unwrap();
        let simulation = Arc::new(Simulation::default());
        let app = application(&sandbox, &simulation);
        add_source(&app, SourceKind::Folder, &folder);
        add_source(&app, SourceKind::File, &file);
        let ready = wait_view(&app, |s| s.count == 1 && s.page.is_some());
        let stamp = ready.page.as_ref().unwrap().stamp();
        let track = select(&app, &ready, 0);
        mode_format(&app, ExclusiveFormat::Pcm16);
        command(&app, || Command::Play);
        admitted(&app, track);
        simulation.credit.store(64, Ordering::Release);
        let consumed = wait_view(&app, |s| {
            s.playback
                .as_ref()
                .is_some_and(|p| p.clock_available && p.played_position_frames >= 64)
        });
        let original_generation = consumed.playback.as_ref().unwrap().device_generation;
        let original_session = consumed.playback.as_ref().unwrap().source_session;
        if paused {
            command(&app, || Command::Pause);
            wait_view(&app, |s| {
                !s.queues.busy
                    && s.playback.as_ref().is_some_and(|p| {
                        p.state == DeviceState::Paused
                            && p.output_stop_acknowledged
                            && p.worker_completed
                    })
            });
        }
        let view = list(&app, 0);
        let page = view.sources.page.as_ref().unwrap();
        let folder_id = page
            .sources
            .iter()
            .find(|r| r.kind == SourceKind::Folder)
            .unwrap()
            .id;
        let file_id = page
            .sources
            .iter()
            .find(|r| r.kind == SourceKind::File)
            .unwrap()
            .id;
        let retained = remove(&app, &view, folder_id);
        eprintln!(
            "source union owners paused={paused}: consumed_queue={:?}, before_queue={:?}, after_queue={:?}, error={:?}, retirement={:?}",
            (
                consumed.queues.busy,
                consumed.queues.operation,
                consumed.queues.completed,
                consumed.transport_epoch
            ),
            (
                view.queues.busy,
                view.queues.operation,
                view.queues.completed,
                view.transport_epoch
            ),
            (
                retained.queues.busy,
                retained.queues.operation,
                retained.queues.completed,
                retained.transport_epoch
            ),
            retained.error,
            retained.queues.last_retirement
        );
        let before = view.playback.as_ref().unwrap();
        let after = retained.playback.as_ref().unwrap();
        eprintln!(
            "source union paused={paused}: before={:?}, after={:?}",
            (
                before.state,
                before.generation,
                before.source_session,
                before.played_position_frames,
                before.position_frames,
                before.clock_available
            ),
            (
                after.state,
                after.generation,
                after.source_session,
                after.played_position_frames,
                after.position_frames,
                after.clock_available
            )
        );
        assert_eq!(retained.playing, Some(track));
        assert_eq!(retained.selected, Some(track));
        assert_eq!(after.source_session, original_session);
        assert_eq!(after.device_generation, original_generation);
        assert!(retained.playback.as_ref().unwrap().played_position_frames >= 64);
        assert_eq!(
            retained.playback.as_ref().unwrap().state,
            if paused {
                DeviceState::Paused
            } else {
                DeviceState::Playing
            }
        );
        let committed = remove(&app, &retained, file_id);
        assert!(committed.sources.page.as_ref().unwrap().sources.is_empty());
        // SQL membership loss and the original playback owner's stop/IO/join
        // acknowledgment are separate fences. Do not infer the latter from a
        // refreshed source list, or substitute another generation's receipt.
        let removed = wait_view(&app, |s| {
            s.playing.is_none()
                && !s.queues.busy
                && s.queues.last_retirement.is_some_and(|r| {
                    r.retired_generation == original_generation
                        && r.source_session == original_session
                        && r.consumed_frame.is_some_and(|frame| frame >= 64)
                        && r.consumed_identity
                            .is_some_and(|i| i.output_epoch == original_generation)
                        && r.output_stop_acknowledged
                        && r.io_completed
                        && r.output_owner_joined
                        && r.reusable
                })
        });
        assert_eq!(removed.playing, None);
        assert_eq!(removed.selected, None);
        // This fixture has consumed frames. Its original cursor therefore
        // reaches ValidateCursor, rather than the old no-cursor diagnostic.
        assert_eq!(
            removed.error.as_deref(),
            Some(
                "The consumed queue member lost library membership; playback stopped without selecting another member."
            )
        );
        let empty = wait_view(&app, |s| {
            s.count == 0 && s.page.as_ref().is_some_and(|p| p.rows().is_empty())
        });
        // Exact old UI row and old central epoch cannot resurrect a pinned file.
        command(&app, || Command::Activate { track, stamp });
        command(&app, || Command::PlayPause {
            pause: false,
            expected_epoch: ready.transport_epoch,
        });
        command(&app, || Command::Next);
        command(&app, || Command::Play);
        let rejected = wait_view(&app, |s| {
            !s.queues.busy && s.queues.completed > removed.queues.completed
        });
        assert!(rejected.queues.selected.is_some());
        assert_eq!(rejected.playing, None);
        assert_eq!(rejected.selected, None);
        assert!(rejected.queues.current.is_none() && rejected.queues.target.is_none());
        assert_eq!(simulation.attempts.lock().unwrap().len(), 1);
        assert!(empty.sources.page.as_ref().unwrap().sources.is_empty());
        finish(app);
        assert!(
            simulation
                .records
                .lock()
                .unwrap()
                .iter()
                .all(|r| r.released)
        );
        assert_eq!(fs::read(&file).unwrap(), original);
    }
}

fn owner_page(owner: &mut Owner) {
    owner.list_sources(0);
    let start = Instant::now();
    loop {
        if let Some(reply) = owner.library.poll_source_result() {
            owner.source_result(reply);
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(10));
        thread::yield_now();
    }
}
#[test]
fn source_management_busy_error_and_mismatched_mailbox_are_not_success() {
    let sandbox = Sandbox::new("source-busy-error");
    let mut owner = crate::application::tests::owner(&sandbox);
    let folder = sandbox.paths.root().join("empty");
    fs::create_dir(&folder).unwrap();
    let request = owner
        .library
        .try_import_source(SourceKind::Folder, &folder)
        .unwrap();
    let start = Instant::now();
    while owner.library.import_progress().request_id != request
        || !owner.library.import_progress().finished()
    {
        assert!(start.elapsed() < Duration::from_secs(10));
        thread::yield_now();
    }
    owner_page(&mut owner);
    let id = owner.view.sources.page.as_ref().unwrap().sources[0].id;
    owner.request_source_removal(id, owner.view.sources.page_request);
    let token = owner.view.sources.confirmation.as_ref().unwrap().token;
    let (_, control) = owner.library.import_test_owners();
    control.begin().unwrap();
    owner.confirm_source_removal(token);
    assert!(!owner.view.sources.removing);
    assert!(
        owner
            .view
            .sources
            .message
            .contains("Cancel the active job explicitly or wait")
    );
    assert!(
        control.busy_for_test(),
        "removal must never cancel unrelated import work"
    );
    owner.command(Command::ImportSource {
        kind: SourceKind::Folder,
        path: folder,
    });
    assert!(
        owner
            .view
            .error
            .as_ref()
            .unwrap()
            .contains("Cancel the active job explicitly or wait")
    );
    control.abandon();
    owner.cancel_source_removal(token);
    owner.list_sources(0);
    let pending_request = match owner.maintenance {
        Some(PendingMaintenance::List { request, .. }) => request,
        _ => panic!(),
    };
    owner.source_result(SourceResult {
        request_id: pending_request + 1,
        result: Err(crate::worker::LibraryError::InvalidSource),
    });
    assert!(owner.view.sources.pending);
    owner.source_result(SourceResult {
        request_id: pending_request,
        result: Err(crate::worker::LibraryError::InvalidSource),
    });
    assert!(!owner.view.sources.pending);
    assert!(owner.view.sources.message.contains("failed"));
    assert!(
        owner
            .view
            .sources
            .page
            .as_ref()
            .unwrap()
            .sources
            .iter()
            .any(|s| s.id == id)
    );
    // The actual delayed Page cannot overwrite the error or acknowledge a new request.
    let start = Instant::now();
    loop {
        if let Some(reply) = owner.library.poll_source_result() {
            assert!(matches!(reply.result, Ok(SourceResponse::Page(_))));
            owner.source_result(reply);
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(10));
        thread::yield_now();
    }
    assert!(owner.view.sources.message.contains("failed"));
}

#[test]
fn source_management_removal_retires_delayed_source_navigation_preparation_and_retry() {
    let sandbox = Sandbox::new("source-stale-completions");
    let file = sandbox.paths.root().join("generated.wav");
    wave(&file, "Generated delayed source", 48_000, 2, 1024);
    let original = fs::read(&file).unwrap();
    let mut owner = crate::application::tests::owner(&sandbox);
    let import = owner
        .library
        .try_import_source(SourceKind::File, &file)
        .unwrap();
    let start = Instant::now();
    while owner.library.import_progress().request_id != import
        || !owner.library.import_progress().finished()
    {
        assert!(start.elapsed() < Duration::from_secs(10));
        thread::yield_now();
    }
    owner_page(&mut owner);
    let id = owner.view.sources.page.as_ref().unwrap().sources[0].id;
    owner
        .library
        .try_source(TrackId::new(1).unwrap(), 800)
        .unwrap();
    let start = Instant::now();
    let (source, revision) = loop {
        if let Some(LibraryResult::Source {
            source: Some(source),
            db_generation,
            ..
        }) = owner.library.try_result()
        {
            break (source, db_generation);
        }
        assert!(start.elapsed() < Duration::from_secs(10));
        thread::yield_now();
    };
    let track = source.anchor.id();
    owner.view.selected = Some(track);
    owner.resolve(track);
    let old_request = owner.source.as_ref().unwrap().request;
    let old_epoch = owner.epoch;
    owner.navigation = Some(PendingNavigation {
        epoch: old_epoch,
        request: 801,
        direction: Navigation::Next,
    });
    owner.nav_retry = true;
    owner.request_source_removal(id, owner.view.sources.page_request);
    let token = owner.view.sources.confirmation.as_ref().unwrap().token;
    owner.confirm_source_removal(token);
    assert!(owner.view.sources.removing);
    // Admission alone cannot retire transport: overlapping registrations may
    // keep this source valid. Preserve the exact original requests until SQL.
    assert_eq!(owner.epoch, old_epoch);
    assert_eq!(owner.source.as_ref().unwrap().request, old_request);
    assert_eq!(owner.navigation.as_ref().unwrap().request, 801);
    owner.command(Command::Play);
    assert_eq!(
        owner.source.as_ref().unwrap().request,
        old_request,
        "maintenance blocks replacement playback intent"
    );
    let start = Instant::now();
    loop {
        if let Some(reply) = owner.library.poll_source_result() {
            let SourceResponse::Removed(removal) = reply.result.as_ref().unwrap() else {
                panic!("Expected original SQL removal acknowledgment")
            };
            assert_eq!(removal.id, id);
            assert!(removal.existed && !removal.watched_track_available);
            assert_eq!(removal.deleted_tracks, 1);
            owner.source_result(reply);
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(10));
        thread::yield_now();
    }
    // Actual final membership loss retires the old action before its delayed
    // completions can be delivered, independently of request admission.
    assert!(owner.source.is_none() && owner.navigation.is_none() && owner.pending_start.is_none());
    assert!(owner.epoch > old_epoch);
    owner.result(LibraryResult::Source {
        request_id: old_request,
        db_generation: revision,
        source: Some(source),
    });
    owner.result(LibraryResult::NavigationRetired {
        request_id: 801,
        db_generation: revision,
        current_db_generation: revision,
    });
    owner.prepared(Prepared {
        epoch: old_epoch,
        revision,
        result: Err("obsolete preparation must stay invisible"),
    });
    assert!(!owner.source_retry && !owner.nav_retry);
    assert!(owner.playback.is_none() && owner.view.error.is_none());
    owner.retries();
    selection_retirement::settle_membership(&mut owner);
    assert!(
        owner.source.is_none() && owner.navigation.is_none() && owner.selected_source.is_none()
    );
    assert_eq!(owner.view.selected, None);
    assert_eq!(fs::read(file).unwrap(), original);
}
