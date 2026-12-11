use super::*;

fn playing_a_selected_b(overlap: bool) {
    let sandbox = Sandbox::new("independent-source-selection");
    neutral_transport_settings(&sandbox);
    let a = sandbox.paths.root().join("generated-a.wav");
    let folder = sandbox.paths.root().join("selected-b");
    fs::create_dir(&folder).unwrap();
    let b = folder.join("generated-b.wav");
    wave(&a, "Generated A", 48_000, 2, 48_000);
    wave(&b, "Generated B", 48_000, 2, 48_000);
    let original = (fs::read(&a).unwrap(), fs::read(&b).unwrap());
    let simulation = Arc::new(Simulation::default());
    let app = application(&sandbox, &simulation);
    add_source(&app, SourceKind::File, &a);
    if overlap {
        add_source(&app, SourceKind::Folder, &folder);
    }
    add_source(&app, SourceKind::File, &b);
    let ready = wait_view(&app, |s| s.count == 2 && s.page.is_some());
    let first = select(&app, &ready, 0);
    mode_format(&app, ExclusiveFormat::Pcm16);
    command(&app, || Command::Play);
    admitted(&app, first);
    simulation.credit.store(64, Ordering::Release);
    wait_view(&app, |s| {
        !s.queues.busy
            && s.playback
                .as_ref()
                .is_some_and(|p| p.clock_available && p.played_position_frames >= 64)
    });
    let current = wait_view(&app, |s| s.count == 2 && s.page.is_some());
    let selected = select(&app, &current, 1);
    assert_ne!(first, selected);
    let view = list(&app, 0);
    let id = view
        .sources
        .page
        .as_ref()
        .unwrap()
        .sources
        .iter()
        .find(|s| s.kind == SourceKind::File && s.path.ends_with("generated-b.wav"))
        .unwrap()
        .id;
    let before = view.playback.as_ref().unwrap().clone();
    remove(&app, &view, id);
    let after = wait_view(&app, |s| !s.queues.busy);
    let playback = after.playback.as_ref().unwrap();
    let observed_selection = after.selected;
    assert_eq!(after.playing, Some(first));
    assert_eq!(
        (
            playback.generation,
            playback.device_generation,
            playback.source_session
        ),
        (
            before.generation,
            before.device_generation,
            before.source_session
        )
    );
    assert_eq!(playback.state, DeviceState::Playing);
    assert!(playback.clock_available && playback.played_position_frames >= 64);
    assert_eq!(simulation.attempts.lock().unwrap().len(), 1);
    assert!(
        simulation
            .records
            .lock()
            .unwrap()
            .iter()
            .all(|r| !r.released)
    );
    finish(app);
    assert!(
        simulation
            .records
            .lock()
            .unwrap()
            .iter()
            .all(|r| r.released)
    );
    assert_eq!((fs::read(&a).unwrap(), fs::read(&b).unwrap()), original);
    assert_eq!(
        observed_selection,
        overlap.then_some(selected),
        "Selection B must follow its own membership while playing A remains unchanged"
    );
}

#[test]
fn source_selection_final_loss_of_highlighted_b_keeps_playing_a() {
    playing_a_selected_b(false);
}

#[test]
fn source_selection_overlapping_highlighted_b_keeps_selection_and_playing_a() {
    playing_a_selected_b(true);
}

fn receive_source(owner: &mut Owner) -> SourceResult {
    let started = Instant::now();
    loop {
        if let Some(reply) = owner.library.poll_source_result() {
            return reply;
        }
        assert!(started.elapsed() < Duration::from_secs(10));
        thread::yield_now();
    }
}

pub(super) fn settle_membership(owner: &mut Owner) {
    let started = Instant::now();
    while owner.view.sources.selection_check.is_some() {
        owner.source_catalog();
        if let Some(reply) = owner.library.poll_source_result() {
            owner.source_result(reply);
        }
        assert!(started.elapsed() < Duration::from_secs(10));
        thread::yield_now();
    }
}

fn import_file(owner: &Owner, file: &std::path::Path) {
    let id = owner
        .library
        .try_import_source(SourceKind::File, file)
        .unwrap();
    let started = Instant::now();
    loop {
        let p = owner.library.import_progress();
        if p.request_id == id && p.retired {
            assert_eq!(p.status, crate::import::ImportStatus::Completed);
            return;
        }
        assert!(started.elapsed() < Duration::from_secs(10));
        thread::yield_now();
    }
}

fn captured_removal() -> (Sandbox, Owner, SourceResult, std::path::PathBuf, Vec<u8>) {
    let sandbox = Sandbox::new("captured-selection-removal");
    let b = sandbox.paths.root().join("selected-b.wav");
    let c = sandbox.paths.root().join("newer-c.wav");
    wave(&b, "Generated B", 48_000, 2, 1024);
    wave(&c, "Generated C", 48_000, 2, 1024);
    let original = fs::read(&b).unwrap();
    let mut owner = crate::application::tests::owner(&sandbox);
    import_file(&owner, &b);
    import_file(&owner, &c);
    owner.view.selected = Some(TrackId::new(1).unwrap());
    owner.selected_query = Some(owner.query.clone());
    owner_page(&mut owner);
    let source = owner
        .view
        .sources
        .page
        .as_ref()
        .unwrap()
        .sources
        .iter()
        .find(|s| s.path.ends_with("selected-b.wav"))
        .unwrap()
        .id;
    owner.request_source_removal(source, owner.view.sources.page_request);
    let token = owner.view.sources.confirmation.as_ref().unwrap().token;
    owner.confirm_source_removal(token);
    let reply = receive_source(&mut owner);
    assert!(matches!(&reply.result, Ok(SourceResponse::Removed(r)) if r.deleted_tracks == 1));
    (sandbox, owner, reply, b, original)
}

#[test]
fn source_selection_late_removal_reply_preserves_newer_highlight() {
    let (_sandbox, mut owner, reply, b, original) = captured_removal();
    owner.view.selected = Some(TrackId::new(2).unwrap());
    owner.source_result(reply);
    assert_eq!(owner.view.selected, Some(TrackId::new(2).unwrap()));
    assert!(owner.selected_query.is_some());
    assert!(owner.view.sources.selection_check.is_none());
    assert_eq!(fs::read(b).unwrap(), original);
}

#[test]
fn source_selection_late_membership_reply_preserves_newer_highlight() {
    let (_sandbox, mut owner, reply, b, original) = captured_removal();
    owner.source_result(reply);
    owner.source_catalog();
    let proof = receive_source(&mut owner);
    assert!(
        matches!(&proof.result, Ok(SourceResponse::Membership(p)) if !p.available && p.track == TrackId::new(1).unwrap())
    );
    owner.view.selected = Some(TrackId::new(2).unwrap());
    owner.source_result(proof);
    assert_eq!(owner.view.selected, Some(TrackId::new(2).unwrap()));
    assert!(owner.selected_query.is_some());
    assert!(owner.view.sources.selection_check.is_none());
    assert_eq!(fs::read(b).unwrap(), original);
}

#[test]
fn source_selection_stale_membership_reply_rechecks_without_removing_replacement() {
    let (_sandbox, mut owner, reply, b, original) = captured_removal();
    owner.source_result(reply);
    owner.source_catalog();
    let proof = receive_source(&mut owner);
    let SourceResponse::Membership(observed) = proof.result.as_ref().unwrap() else {
        panic!("Membership reply required")
    };
    assert!(!observed.available);
    assert_eq!(observed.track, TrackId::new(1).unwrap());
    import_file(&owner, &b);
    assert_ne!(observed.db_generation, owner.library.database_generation());
    owner.source_result(proof);
    assert_eq!(
        owner.view.selected,
        Some(TrackId::new(1).unwrap()),
        "An old SQL revision cannot clear selection"
    );
    assert!(owner.selected_query.is_some());
    assert_eq!(
        owner.view.sources.selection_check,
        Some(TrackId::new(1).unwrap())
    );
    settle_membership(&mut owner);
    assert!(owner.view.selected.is_none() && owner.selected_query.is_none());
    owner
        .library
        .try_source_membership(TrackId::new(3).unwrap(), 900)
        .unwrap();
    let replacement = receive_source(&mut owner);
    assert!(
        matches!(replacement.result, Ok(SourceResponse::Membership(p)) if p.available && p.track == TrackId::new(3).unwrap()),
        "Only a read was retried; replacement membership must survive"
    );
    assert_eq!(fs::read(b).unwrap(), original);
}

#[test]
fn source_selection_failed_check_preserves_highlight_and_ignores_late_reply() {
    let (_sandbox, mut owner, reply, b, original) = captured_removal();
    owner.source_result(reply);
    owner.source_catalog();
    let proof = receive_source(&mut owner);
    owner.source_result(SourceResult {
        request_id: proof.request_id,
        result: Err(crate::worker::LibraryError::InvalidSource),
    });
    owner.source_result(proof);
    assert_eq!(owner.view.selected, Some(TrackId::new(1).unwrap()));
    assert!(owner.selected_query.is_some());
    assert!(owner.view.sources.selection_check.is_none());
    assert!(
        owner
            .view
            .error
            .as_ref()
            .is_some_and(|e| e.contains("Selection membership check failed"))
    );
    assert_eq!(fs::read(b).unwrap(), original);
}
