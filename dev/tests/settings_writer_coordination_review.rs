//! Retained settings attempts and final preference slots; no device is opened.
use super::*;
use crate::{eq_contract::*, test_support::Sandbox};

fn wait(mut predicate: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    while !predicate() {
        assert!(std::time::Instant::now() < deadline);
        thread::yield_now();
    }
}

fn app(owner: &Owner) -> Application {
    Application {
        shared: owner.shared.clone(),
        owner: Mutex::new((None, false)),
    }
}

#[test]
fn eq_readback_joins_stopped_owner_and_retains_original_attempt_through_close() {
    let sandbox = Sandbox::new("settings-review-stopped-eq-readback");
    let mut owner = super::super::tests::owner(&sandbox);
    let initial = owner.saved_eq_settings().clone();
    let candidate = initial.apply_action(&ProfileAction::New).unwrap();
    let token = OperationToken::new(2901).unwrap();
    owner
        .start_eq_settings_save(token, candidate.clone())
        .unwrap();
    let writer = owner.settings_writer.writer.as_mut().unwrap();
    writer.jobs.take();
    writer.owner.take().unwrap().join().unwrap();
    let bytes = std::fs::read(sandbox.paths.settings_path()).unwrap();
    // Lose the original ACK, then retire its recovery owner before delivery.
    // Production must retain uncertainty when that readback ACK is also lost.
    writer.results.try_recv().unwrap();
    owner.metadata_save_tick();
    let writer = owner.settings_writer.writer.as_mut().unwrap();
    assert!(writer.recovery == RecoveryPass::ReadbackRecovery);
    writer.jobs.take();
    wait(|| writer.owner.as_ref().unwrap().is_finished());
    writer.results.try_recv().unwrap();
    owner.metadata_save_tick();
    assert_eq!(
        owner.take_eq_settings_save_result().unwrap().disposition,
        SaveDisposition::Uncertain
    );
    let retained = owner
        .settings_writer
        .transaction
        .retained_attempt()
        .unwrap()
        .clone();
    let stopped = owner
        .settings_writer
        .writer
        .as_ref()
        .unwrap()
        .owner
        .as_ref()
        .unwrap()
        .thread()
        .id();
    let gate = owner.shared.metadata_write_gate.clone();
    let hold = gate.arm();
    owner.retry_uncertain_eq_readback().unwrap();
    wait(|| gate.reached.load(Ordering::Acquire));
    let writer = owner.settings_writer.writer.as_ref().unwrap();
    assert_ne!(writer.owner.as_ref().unwrap().thread().id(), stopped);
    let checking = writer.inflight.as_ref().unwrap();
    assert_eq!(checking.owner, retained.owner);
    assert!(Arc::ptr_eq(&checking.settings, &retained.settings));
    assert!(Arc::ptr_eq(
        &checking.candidate_bytes,
        &retained.candidate_bytes
    ));
    assert!(Arc::ptr_eq(&checking.previous, &retained.previous));
    assert!(owner.settings_outcome_uncertain());
    assert_eq!(owner.saved_eq_settings(), &initial);
    // A replacement would panic; this successor may only read the saved state.
    writer.stop_before_replace.store(true, Ordering::Release);
    app(&owner).request_close();
    drop(hold);
    owner.close_metadata_saves();
    let result = owner.take_eq_settings_save_result().unwrap();
    assert_eq!(result.token, token);
    assert_eq!(result.disposition, SaveDisposition::Durable);
    assert_eq!(owner.saved_eq_settings(), &candidate);
    assert!(!owner.settings_writer_io_active());
    assert!(!owner.settings_outcome_uncertain());
    assert_eq!(std::fs::read(sandbox.paths.settings_path()).unwrap(), bytes);
}

#[test]
fn rapid_preference_edits_survive_pending_document_and_close() {
    let sandbox = Sandbox::new("settings-review-rapid-final-slots");
    let mut owner = super::super::tests::owner(&sandbox);
    let client = app(&owner);
    let gate = owner.shared.metadata_write_gate.clone();
    let hold = gate.arm();
    let mirror = owner.library.field_mirror_gate();
    let mirror_hold = mirror.arm();
    owner.library.lose_next_field_mirror_reply();
    let mut draft = owner.view.metadata.saved.as_ref().clone();
    draft.artist.swap(0, 1);
    client
        .try_save_metadata(draft.clone(), draft.revision, 2902)
        .unwrap();
    owner.metadata_save_tick();
    wait(|| gate.reached.load(Ordering::Acquire));
    wait(|| mirror.reached.load(Ordering::Acquire));
    let original = owner
        .settings_writer
        .writer
        .as_ref()
        .unwrap()
        .inflight
        .as_ref()
        .unwrap()
        .settings
        .clone();
    for index in 0..1024 {
        let mut presentation = settings::PresentationSettings::default();
        presentation.sidebar_expanded = index % 2 != 0;
        presentation.fonts.regular = 20 + index % 20;
        client.set_presentation_preferences(presentation);
        client.set_motion_speed(if index % 2 == 0 {
            settings::MotionSpeed::Normal
        } else {
            settings::MotionSpeed::Fast
        });
        client.set_lyric_preferences(settings::LyricPreferences {
            active_opacity: 90,
            inactive_opacity: 30,
            follow_inactivity_seconds: 5,
        });
        client.set_presentation(
            settings::WindowGeometry {
                width: 1000 + index as u32,
                height: 800,
                maximized: false,
            },
            [200, 150, 130, 90],
        );
    }
    assert_eq!(
        original.presentation,
        settings::PresentationSettings::default()
    );
    assert_eq!(owner.view.metadata.saved.revision, 1);
    let mut unsaved = draft.clone();
    unsaved.artist.swap(1, 2);
    assert_eq!(
        client.try_save_metadata(unsaved.clone(), 1, 2903),
        Err(CommandAdmission::Full)
    );
    let latest = owner.current_settings(owner.view.metadata.saved.as_ref().clone());
    drop(hold);
    client.request_close();
    std::thread::scope(|scope| {
        let observer = owner.shared.clone();
        scope.spawn(move || {
            wait(|| observer.snapshot.lock().unwrap().state == ApplicationState::Closing);
            drop(mirror_hold);
        });
        owner.run();
    });
    assert_eq!(owner.view.state, ApplicationState::Closed);
    assert!(owner.view.shutdown_error.is_none(), "{:?}", owner.view.shutdown_error);
    let saved = settings::load_settings_owned(&sandbox.paths, &owner.installation).unwrap();
    assert_eq!(
        saved.metadata,
        draft.saved_after(&MetadataSettings::default()).unwrap()
    );
    assert_ne!(unsaved.artist, saved.metadata.artist);
    assert_eq!(saved.presentation, latest.presentation);
    assert_eq!(saved.lyrics, latest.lyrics);
    assert_eq!(saved.motion_speed, latest.motion_speed);
    assert_eq!(saved.window, latest.window);
    assert_eq!(saved.columns, latest.columns);
}

#[test]
fn playback_readback_joins_stopped_owner_and_preserves_request_identity() {
    let sandbox = Sandbox::new("settings-review-stopped-playback-readback");
    let mut owner = super::super::tests::owner(&sandbox);
    let original = owner.saved_playback_preferences();
    let mut draft = original;
    draft.launch_autoplay = !draft.launch_autoplay;
    owner
        .start_playback_preferences_save(2904, original.revision, draft)
        .unwrap();
    let writer = owner.settings_writer.writer.as_mut().unwrap();
    writer.jobs.take();
    writer.owner.take().unwrap().join().unwrap();
    writer.results.try_recv().unwrap();
    let bytes = std::fs::read(sandbox.paths.settings_path()).unwrap();
    owner.metadata_save_tick();
    let writer = owner.settings_writer.writer.as_mut().unwrap();
    writer.jobs.take();
    wait(|| writer.owner.as_ref().unwrap().is_finished());
    writer.results.try_recv().unwrap();
    owner.metadata_save_tick();
    let result = owner.take_playback_preferences_save_result().unwrap();
    assert!(matches!(
        result.outcome,
        settings::ConfirmedSave::Uncertain(_)
    ));
    assert_eq!(result.request_id, 2904);
    assert_eq!(owner.saved_playback_preferences(), original);
    let retained = owner
        .settings_writer
        .transaction
        .retained_attempt()
        .unwrap()
        .clone();
    assert!(
        owner
            .retry_uncertain_playback_preferences_readback(2905)
            .is_err()
    );
    let gate = owner.shared.metadata_write_gate.clone();
    let hold = gate.arm();
    owner
        .retry_uncertain_playback_preferences_readback(2904)
        .unwrap();
    wait(|| gate.reached.load(Ordering::Acquire));
    let writer = owner.settings_writer.writer.as_ref().unwrap();
    let checking = writer.inflight.as_ref().unwrap();
    assert!(Arc::ptr_eq(&checking.settings, &retained.settings));
    assert!(Arc::ptr_eq(&checking.previous, &retained.previous));
    writer.stop_before_replace.store(true, Ordering::Release);
    app(&owner).request_close();
    drop(hold);
    owner.close_metadata_saves();
    let result = owner.take_playback_preferences_save_result().unwrap();
    assert!(matches!(result.outcome, settings::ConfirmedSave::Durable));
    assert_eq!(result.request_id, 2904);
    assert_eq!(result.candidate, draft.saved_after(original).unwrap());
    assert_eq!(owner.saved_playback_preferences(), result.candidate);
    assert_eq!(std::fs::read(sandbox.paths.settings_path()).unwrap(), bytes);
}
