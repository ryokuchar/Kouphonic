//! GPL-3.0-only. Focused Summary presentation and request-ownership controls.
use super::*;

fn admit(owner: &mut Owner, deny: bool) -> u64 {
    assert!(owner.metadata.pending.is_none());
    if deny {
        crate::worker::metadata::terminal_repair::independent_review::arm_summary_denial();
    }
    // Test-only re-admission at the existing mailbox boundary. There is no
    // product Summary Retry action and the production one-shot latch stays set.
    let request = owner.next_request();
    owner.library.try_metadata_refresh_summary(request).unwrap();
    owner.metadata.summary_requested = true;
    owner.metadata.pending = Some(PendingMetadata::Summary { request });
    request
}
fn response(owner: &Owner) -> MetadataDetailsResult {
    wait(|| crate::worker::metadata::terminal_repair::ready(&owner.library));
    owner.library.poll_metadata_details().unwrap()
}
fn dispatch(owner: &mut Owner, reply: MetadataDetailsResult) {
    let key = current(owner);
    owner.metadata_reply(reply, key);
}

#[test]
fn sf01_bounded_error_and_successful_new_request_preserve_generic_error() {
    let sandbox = Sandbox::new("sf01-recovery");
    history(&sandbox, 42);
    let mut owner = owner(&sandbox);
    let failed = admit(&mut owner, false);
    let mut reply = response(&owner);
    reply.result = Err(LibraryError::Io(std::io::Error::other(format!(
        "Generated history read cause: {}",
        "😀".repeat(1024)
    ))));
    owner.view.state = ApplicationState::Error;
    owner.view.error = Some("Independent recoverable Application error".into());
    let global = owner.view.error.clone();
    dispatch(&mut owner, reply);
    assert!(owner.view.library_failure.is_none());
    assert!(owner.metadata.pending.is_none());
    assert_eq!(owner.view.error, global);
    let message = owner.view.metadata.refresh_message.clone();
    assert!(message.starts_with("Metadata reread history unavailable:"));
    assert!(message.contains("Generated history read cause:"));
    assert!(message.len() <= 2048 && !message.contains('\u{FFFD}'));
    let next = admit(&mut owner, false);
    assert!(next > failed);
    let reply = response(&owner);
    assert!(matches!(
        reply.result,
        Ok(DetailsResponse::Summary(Some(_)))
    ));
    dispatch(&mut owner, reply);
    assert!(
        owner
            .view
            .metadata
            .refresh_message
            .contains("Previous reread 42: complete")
    );
    assert!(!owner.view.metadata.refresh_message.contains("unavailable"));
    assert_eq!(owner.view.error, global);
    assert_eq!(owner.view.state, ApplicationState::Error);
    assert!(owner.view.library_failure.is_none());
    println!(
        "SF01_RECOVERY bounded_unicode_cause=true new_request={next} old_request={failed} actual_success_clears_error=true generic_error_preserved=true"
    );
    finish(owner, false);
}

#[test]
fn sf01_empty_history_keeps_truthful_default_and_one_shot() {
    let sandbox = Sandbox::new("sf01-empty");
    let mut owner = owner(&sandbox);
    let before = owner.view.metadata.refresh_message.clone();
    owner.metadata_tick();
    let request = owner.metadata.pending.as_ref().unwrap().request();
    let reply = response(&owner);
    assert!(matches!(reply.result, Ok(DetailsResponse::Summary(None))));
    dispatch(&mut owner, reply);
    assert_eq!(owner.view.metadata.refresh_message, before);
    assert!(owner.metadata.pending.is_none());
    for _ in 0..16 {
        owner.metadata_tick();
    }
    assert_eq!(owner.request, request);
    assert!(owner.view.library_failure.is_none());
    println!("SF01_EMPTY actual_none_preserves_default=true no_automatic_retry=true");
    finish(owner, false);
}

#[test]
fn sf01_old_duplicate_and_database_retired_errors_do_not_own_message() {
    let sandbox = Sandbox::new("sf01-stale");
    history(&sandbox, 42);
    let mut owner = owner(&sandbox);
    let first = admit(&mut owner, true);
    let old = response(&owner);
    assert!(matches!(old.result, Err(LibraryError::Sql(_))));
    // Temporarily remove the old frontend owner to model a captured newer
    // request. Re-admission uses the actual released backend slot and new ID.
    owner.metadata.pending = None;
    let current = admit(&mut owner, false);
    let before = owner.view.metadata.refresh_message.clone();
    dispatch(&mut owner, old);
    assert_eq!(owner.metadata.pending.as_ref().unwrap().request(), current);
    assert_eq!(owner.view.metadata.refresh_message, before);
    let reply = response(&owner);
    dispatch(&mut owner, reply);
    let success = owner.view.metadata.refresh_message.clone();
    let database = owner.library.database_generation();
    dispatch(
        &mut owner,
        MetadataDetailsResult {
            request_id: first,
            track: None,
            db_generation: database,
            result: Err(LibraryError::Io(std::io::Error::other(
                "Old duplicate error",
            ))),
        },
    );
    assert_eq!(owner.view.metadata.refresh_message, success);
    let stale = admit(&mut owner, true);
    wait(|| crate::worker::metadata::terminal_repair::ready(&owner.library));
    let old_database = owner.library.database_generation();
    selected(&mut owner, &sandbox); // A genuine import changes the DB generation.
    assert!(owner.library.database_generation() > old_database);
    let reply = response(&owner);
    assert_eq!(reply.request_id, stale);
    assert!(matches!(reply.result, Ok(DetailsResponse::Retired)));
    dispatch(&mut owner, reply);
    assert!(owner.metadata.pending.is_none());
    assert_eq!(owner.view.metadata.refresh_message, success);
    assert!(owner.view.library_failure.is_none());
    println!(
        "SF01_STALE mismatched_error_preserves_new_pending=true duplicate_ignored=true actual_db_stale_error_retired=true"
    );
    finish(owner, false);
}

#[test]
fn sf01_explicit_refresh_owns_feedback_during_active_and_retired_observation() {
    for deny in [true, false] {
        let sandbox = Sandbox::new("sf01-refresh-owner");
        history(&sandbox, 42);
        let mut owner = owner(&sandbox);
        selected(&mut owner, &sandbox);
        let (_, control) = owner.library.import_test_owners();
        let gate = control.hold_refresh_for_test(0);
        let mut held = Some(gate.arm());
        owner.refresh_metadata(1);
        wait(|| gate.reached.load(Ordering::Acquire));
        assert!(!owner.library.metadata_refresh_progress().retired);
        for retired in [false, true] {
            if retired {
                // The active leg's held guard is dropped below, before this
                // phase is entered by the second request on the same owner.
                wait(|| owner.library.metadata_refresh_progress().retired);
            }
            admit(&mut owner, deny);
            let reply = response(&owner);
            assert_eq!(matches!(reply.result, Err(LibraryError::Sql(_))), deny);
            let feedback = owner.view.metadata.refresh_message.clone();
            dispatch(&mut owner, reply);
            owner.observe_metadata_refresh();
            assert!(Arc::ptr_eq(&owner.view.metadata.refresh_message, &feedback));
            assert!(owner.metadata.pending.is_none());
            assert!(owner.view.metadata.refresh.request_id != 0);
            assert_eq!(owner.view.metadata.refresh.retired, retired);
            println!(
                "SF01_REFRESH deny={deny} retired={retired} explicit_feedback_arc_preserved=true"
            );
            if !retired {
                drop(held.take());
            }
        }
        drop(held);
        finish(owner, false);
    }
}

#[test]
fn sf01_fatal_library_error_still_wins_over_buffered_nonfatal_history_error() {
    let sandbox = Sandbox::new("sf01-terminal");
    history(&sandbox, 42);
    let mut owner = owner(&sandbox);
    admit(&mut owner, true);
    let reply = response(&owner);
    assert!(matches!(reply.result, Err(LibraryError::Sql(_))));
    let (control, _) = owner.library.import_test_owners();
    control.terminate(&LibraryError::Io(std::io::Error::other(
        "First fatal library cause",
    )));
    dispatch(&mut owner, reply);
    let global = owner.view.library_failure.clone();
    assert!(
        global
            .as_ref()
            .unwrap()
            .contains("First fatal library cause")
    );
    assert_eq!(owner.view.error, global);
    assert!(
        owner
            .view
            .metadata
            .refresh_message
            .contains("First fatal library cause")
    );
    assert!(!owner.view.metadata.refresh_message.contains("metadata_job"));
    assert!(owner.metadata.pending.is_none());
    assert_eq!(owner.view.state, ApplicationState::Error);
    println!("SF01_TERMINAL genuine_nonfatal_error_cannot_replace_sticky_fatal_cause=true");
    finish(owner, true);
}
