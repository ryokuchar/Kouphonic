//! GPL-3.0-only. Synthetic LT-01 controls through actual Application/SQL owners.
use super::*;
use crate::{test_support::Sandbox, worker::LibraryError};

fn wait(mut predicate: impl FnMut() -> bool) {
    let end = std::time::Instant::now() + Duration::from_secs(15);
    while !predicate() {
        assert!(std::time::Instant::now() < end);
        thread::yield_now();
    }
}
fn history(sandbox: &Sandbox, id: u64) {
    let db = crate::database::Database::open(sandbox.paths.clone()).unwrap();
    let (_, target) = db.begin_metadata_refresh(id, 1).unwrap();
    assert_eq!(target, 0);
    db.finish_metadata_refresh(&crate::import::ImportProgress {
        request_id: id,
        mapping_revision: 1,
        status: crate::import::ImportStatus::Completed,
        ..Default::default()
    })
    .unwrap();
    db.close().unwrap();
}
fn owner(sandbox: &Sandbox) -> Owner {
    super::super::tests::owner(sandbox)
}
fn finish(mut owner: Owner, failed: bool) {
    owner.shared.closing.store(true, Ordering::Release);
    owner.run();
    assert_eq!(owner.view.state, ApplicationState::Closed);
    assert_eq!(owner.view.shutdown_error.is_some(), failed);
}
fn selected(owner: &mut Owner, sandbox: &Sandbox) -> TrackId {
    let path = sandbox.paths.root().join("generated.wav");
    crate::import::tests::tagged_wav(&path, "Generated");
    let job = owner.library.try_import(&path).unwrap();
    wait(|| {
        let progress = owner.library.import_progress();
        progress.request_id == job && progress.retired
    });
    let track = TrackId::new(1).unwrap();
    owner.view.selected = Some(track);
    owner.metadata_visible(true);
    owner.metadata.summary_requested = true;
    track
}
fn current(owner: &Owner) -> DetailsKey {
    DetailsKey {
        track: owner.view.selected,
        query: owner.view.query_generation,
        database: owner.library.database_generation(),
        registry: owner.view.fields.stamp,
        selection: owner.metadata.selection,
    }
}
fn summary_reply(request: u64, database: u64) -> MetadataDetailsResult {
    MetadataDetailsResult {
        request_id: request,
        track: None,
        db_generation: database,
        result: Ok(DetailsResponse::Summary(Some(
            crate::worker::RefreshSummary {
                job_id: 999,
                mapping_revision: 1,
                adapter: "generated".into(),
                status: 1,
                target: 0,
                processed: 0,
                committed: 0,
                errors: 0,
                offline: 0,
                stale: 0,
            },
        ))),
    }
}

#[test]
fn lt01_unanswered_details_and_summary_retire_without_reply_or_retry() {
    for details in [true, false] {
        let sandbox = Sandbox::new("lt01-unanswered");
        history(&sandbox, 42);
        let mut owner = owner(&sandbox);
        if details {
            selected(&mut owner, &sandbox);
        }
        crate::worker::metadata::terminal_repair::arm_failure();
        owner.metadata_tick();
        let request = owner.metadata.pending.as_ref().unwrap().request();
        wait(|| {
            owner.retries();
            owner.view.library_failure.is_some()
        });
        assert!(owner.metadata.pending.is_none());
        assert!(!owner.view.metadata.details_pending);
        assert!(owner.view.metadata.details.is_none());
        let failure = owner.view.library_failure.clone();
        assert!(failure.as_ref().unwrap().contains("panicked"));
        let details_message = owner.view.metadata.details_message.clone();
        let summary_message = owner.view.metadata.refresh_message.clone();
        assert!(details_message.contains("unavailable"));
        assert!(summary_message.contains("unavailable"));
        let total = owner.request;
        for _ in 0..16 {
            owner.metadata_tick();
        }
        let key = current(&owner);
        for id in [request + 1, request] {
            owner.metadata_reply(summary_reply(id, key.database), key);
        }
        assert!(owner.metadata.pending.is_none());
        assert!(owner.metadata.wanted.is_none());
        assert!(owner.metadata.playing_wanted.is_none());
        assert_eq!(owner.request, total);
        assert_eq!(owner.view.metadata.details_message, details_message);
        assert_eq!(owner.view.metadata.refresh_message, summary_message);
        assert_eq!(owner.view.library_failure, failure);
        assert_eq!(owner.view.error, failure);
        assert!(crate::worker::metadata::terminal_repair::reserved(
            &owner.library
        ));
        println!(
            "UNANSWERED details={details} pending=false loading=false stationary_ticks=16 new_requests=0 original_failure_retained=true backend_bounded_until_join=true"
        );
        finish(owner, true);
    }
}

#[test]
fn lt01_buffered_summary_and_dispatch_observe_fatal_before_presentation() {
    for direct_dispatch in [false, true] {
        let sandbox = Sandbox::new("lt01-buffered");
        history(&sandbox, 42);
        let mut owner = owner(&sandbox);
        owner.metadata_tick();
        let request = owner.metadata.pending.as_ref().unwrap().request();
        wait(|| crate::worker::metadata::terminal_repair::ready(&owner.library));
        let (control, _) = owner.library.import_test_owners();
        control.terminate(&LibraryError::InvalidSchema);
        if direct_dispatch {
            // Actual buffered response; terminal is published after the tick's
            // initial observation but before its reply-dispatch boundary.
            let reply = owner.library.poll_metadata_details().unwrap();
            assert_eq!(reply.request_id, request);
            let key = current(&owner);
            owner.metadata_reply(reply, key);
        } else {
            owner.metadata_tick();
        }
        assert_eq!(owner.view.state, ApplicationState::Error);
        assert!(owner.metadata.pending.is_none());
        assert!(owner.view.metadata.refresh_message.contains("unavailable"));
        assert!(
            !owner
                .view
                .metadata
                .refresh_message
                .contains("Previous reread 42")
        );
        let message = owner.view.metadata.refresh_message.clone();
        for _ in 0..16 {
            owner.metadata_tick();
        }
        assert_eq!(owner.view.metadata.refresh_message, message);
        assert_eq!(owner.view.error, owner.view.library_failure);
        println!(
            "BUFFERED direct_dispatch={direct_dispatch} late_history_fenced=true terminal_observed_before_dispatch=true"
        );
        finish(owner, true);
    }
}

#[test]
fn lt01_continuation_and_distinct_playing_projection_retire_together() {
    let sandbox = Sandbox::new("lt01-continuation");
    let mut owner = owner(&sandbox);
    let selected = selected(&mut owner, &sandbox);
    owner.metadata_tick();
    wait(|| {
        owner.metadata_tick();
        owner.view.metadata.details.is_some()
    });
    let original_request = owner.view.metadata.details_request;
    let mut page = owner.view.metadata.details.take().unwrap();
    // Force a bounded continuation boundary, without inventing SQL rows.
    Arc::get_mut(&mut page).unwrap().next_after_value = Some(1);
    owner.view.metadata.details = Some(page);
    owner.metadata_page(true, original_request);
    crate::worker::metadata::terminal_repair::arm_failure();
    owner.metadata_tick();
    assert!(matches!(
        owner.metadata.pending,
        Some(PendingMetadata::Details { .. })
    ));
    let playing = TrackId::new(selected.get() + 1).unwrap();
    let key = PlayingKey {
        track: playing,
        database: owner.library.database_generation(),
        epoch: owner.epoch,
        generation: 7,
        session: 11,
    };
    owner.metadata.playing_key = Some(key);
    owner.metadata.playing_wanted = Some(PlayingProjection::new(key));
    wait(|| {
        owner.retries();
        owner.view.library_failure.is_some()
    });
    assert!(owner.metadata.pending.is_none());
    assert!(owner.metadata.key.is_none());
    assert!(owner.metadata.playing_key.is_none());
    assert!(owner.metadata.playing_wanted.is_none());
    assert!(owner.metadata.wanted.is_none());
    assert!(owner.view.metadata.details.is_none());
    assert!(!owner.view.metadata.details_pending);
    assert_eq!(owner.view.metadata.details_request, 0);
    println!(
        "CONTINUATION selected_and_playing_differ=true selected_page_and_playing_prefix_released=true"
    );
    finish(owner, true);
}

#[test]
fn lt01_normal_details_sql_error_retry_and_new_request_fences_survive() {
    let sandbox = Sandbox::new("lt01-ready-retry");
    let mut owner = owner(&sandbox);
    let track = selected(&mut owner, &sandbox);
    crate::worker::metadata::terminal_repair::arm_sql_error();
    owner.metadata_tick();
    let failed_request = owner.metadata.pending.as_ref().unwrap().request();
    wait(|| {
        owner.metadata_tick();
        !owner.view.metadata.details_pending
    });
    assert!(owner.view.library_failure.is_none());
    assert!(
        owner
            .view
            .metadata
            .details_message
            .contains("Metadata details failed:")
    );
    assert!(crate::worker::metadata::terminal_repair::sql_error_seen());
    owner.metadata_page(false, failed_request);
    owner.metadata_tick();
    let request = owner.metadata.pending.as_ref().unwrap().request();
    assert!(request > failed_request);
    let key = current(&owner);
    let message = owner.view.metadata.details_message.clone();
    owner.metadata_reply(summary_reply(failed_request, key.database), key);
    assert_eq!(owner.metadata.pending.as_ref().unwrap().request(), request);
    assert_eq!(owner.view.metadata.details_message, message);
    wait(|| {
        owner.metadata_tick();
        owner.view.metadata.details.is_some()
    });
    assert_eq!(owner.view.metadata.details.as_ref().unwrap().track, track);
    assert_eq!(owner.view.metadata.details_request, request);
    assert!(!owner.view.metadata.details_pending);
    assert!(owner.view.library_failure.is_none());
    println!(
        "READY actual_nonfatal_sql_error_visible=true retry_generation_advanced=true old_request_fenced=true current_details_accepted=true"
    );
    finish(owner, false);
}

#[test]
fn lt01_normal_summary_closing_and_fresh_owner_numeric_reuse_survive() {
    let sandbox = Sandbox::new("lt01-summary-owner");
    history(&sandbox, 42);
    let mut old = owner(&sandbox);
    old.metadata_tick();
    let request = old.metadata.pending.as_ref().unwrap().request();
    wait(|| crate::worker::metadata::terminal_repair::ready(&old.library));
    finish(old, false); // Closing never dispatches buffered history.
    history(&sandbox, 43);
    let mut fresh = owner(&sandbox);
    fresh.metadata_tick();
    assert_eq!(fresh.metadata.pending.as_ref().unwrap().request(), request);
    wait(|| {
        fresh.metadata_tick();
        fresh.metadata.pending.is_none()
    });
    assert!(
        fresh
            .view
            .metadata
            .refresh_message
            .contains("Previous reread 43: complete")
    );
    assert!(
        !fresh
            .view
            .metadata
            .refresh_message
            .contains("Previous reread 42")
    );
    println!(
        "SUMMARY normal_success=true fresh_owner_same_numeric_id=true old_mailbox_not_transferred=true"
    );
    finish(fresh, false);
}

#[test]
fn lt01_fatal_keeps_refresh_observation_and_admitted_durable_save() {
    let sandbox = Sandbox::new("lt01-save-refresh");
    let mut owner = owner(&sandbox);
    selected(&mut owner, &sandbox);
    owner.refresh_metadata(1);
    wait(|| owner.library.metadata_refresh_progress().retired);
    let progress = owner.library.metadata_refresh_progress();
    let frontend = Application {
        shared: owner.shared.clone(),
        owner: None,
    };
    let mut draft = crate::settings::MetadataSettings::default();
    draft.artist.swap(0, 1);
    frontend.try_save_metadata(draft, 1, 88).unwrap();
    let (control, _) = owner.library.import_test_owners();
    control.terminate(&LibraryError::InvalidSchema);
    owner.metadata_tick();
    assert!(owner.view.library_failure.is_some());
    assert_eq!(owner.view.metadata.refresh.request_id, progress.request_id);
    assert_eq!(owner.view.metadata.refresh.committed, progress.committed);
    assert_eq!(owner.view.metadata.refresh.retired, progress.retired);
    assert!(
        !owner
            .view
            .metadata
            .refresh_message
            .contains("history unavailable")
    );
    frontend.request_close();
    owner.run();
    assert_eq!(owner.view.metadata.saved.revision, 2);
    assert_eq!(owner.view.metadata.save_request, 88);
    assert!(!owner.view.metadata.save_pending);
    assert_eq!(owner.view.metadata.refresh.request_id, progress.request_id);
    assert_eq!(owner.view.metadata.refresh.committed, progress.committed);
    assert_eq!(owner.view.state, ApplicationState::Closed);
    assert!(owner.view.shutdown_error.is_some());
    println!(
        "SAVE fatal_did_not_drop_admitted_save=true saved_revision=2 actual_refresh_observation_preserved=true original_failure_reported_at_join=true"
    );
}
