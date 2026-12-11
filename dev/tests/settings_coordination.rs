//! Original writer/SQL-mirror coordination controls; no audio device is opened.
use super::*;
use crate::test_support::Sandbox;

fn wait(mut predicate: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    while !predicate() {
        assert!(std::time::Instant::now() < deadline);
        thread::yield_now();
    }
}
fn app(owner: &Owner) -> Application {
    Application { shared: owner.shared.clone(), owner: Mutex::new((None, false)) }
}
fn unresolved_mirror(owner: &mut Owner) -> Vec<u8> {
    wait(|| {
        owner.metadata_save_tick();
        owner.view.fields.actions_current()
    });
    // A real complete-document save commits, then its SQL reply is lost and
    // its original readback fails. Keep the unresolved original owner intact.
    owner.library.lose_next_field_mirror_reply();
    let mut draft = owner.saved_playback_preferences();
    draft.launch_autoplay = !draft.launch_autoplay;
    owner.start_playback_preferences_save(1901, draft.revision, draft).unwrap();
    wait(|| {
        owner.metadata_save_tick();
        owner.settings_writer.playback_result.is_some()
    });
    assert!(matches!(owner.take_playback_preferences_save_result().unwrap().outcome,
        settings::ConfirmedSave::Durable));
    wait(|| {
        owner.fields_tick();
        matches!(owner.view.fields.document_sync, fields::FieldDocumentSync::Uncertain { .. })
    });
    owner.library.fail_next_field_mirror();
    wait(|| {
        owner.fields_tick();
        owner.field_mirror_unresolved()
    });
    assert_eq!(owner.settings_write_block_reason(), Some(SettingsWriteBlock::FieldMirrorUnresolved));
    std::fs::read(owner.paths.settings_path()).unwrap()
}
fn close_preserving(owner: &mut Owner, bytes: &[u8]) {
    app(owner).request_close();
    owner.run();
    assert_eq!(owner.view.state, ApplicationState::Closed);
    assert!(owner.view.shutdown_error.as_ref().unwrap().contains("final replacement refused"));
    assert_eq!(std::fs::read(owner.paths.settings_path()).unwrap(), bytes);
}
#[test]
fn unresolved_mirror_refuses_eq_replacement_before_writer_submission() {
    let sandbox = Sandbox::new("settings-coordination-eq");
    let mut owner = super::super::tests::owner(&sandbox);
    let bytes = unresolved_mirror(&mut owner);
    let saved = owner.saved_eq_settings().clone();
    let draft = saved.apply_action(&crate::eq_contract::ProfileAction::New).unwrap();
    assert!(owner.start_eq_settings_save(
        crate::eq_contract::OperationToken::new(1902).unwrap(), draft.clone()).is_err());
    assert_eq!(owner.saved_eq_settings(), &saved);
    assert_eq!(draft.profiles.as_slice().len(), saved.profiles.as_slice().len() + 1);
    assert!(!owner.settings_writer_io_active());
    close_preserving(&mut owner, &bytes);
}
#[test]
fn unresolved_mirror_refuses_playback_replacement_before_writer_submission() {
    let sandbox = Sandbox::new("settings-coordination-playback");
    let mut owner = super::super::tests::owner(&sandbox);
    let bytes = unresolved_mirror(&mut owner);
    let saved = owner.saved_playback_preferences();
    let mut draft = saved;
    draft.launch_autoplay = !draft.launch_autoplay;
    assert!(owner.start_playback_preferences_save(1903, saved.revision, draft).is_err());
    assert_eq!(owner.saved_playback_preferences(), saved);
    assert_ne!(draft, saved);
    assert!(!owner.settings_writer_io_active());
    close_preserving(&mut owner, &bytes);
}
#[test]
fn unresolved_mirror_rejects_admitted_audio_and_preserves_original_receipt() {
    let sandbox = Sandbox::new("settings-coordination-audio");
    let mut owner = super::super::tests::owner(&sandbox);
    let bytes = unresolved_mirror(&mut owner);
    let saved = owner.view.audio.session.saved();
    let mut draft = saved;
    draft.config.force_f64 = !draft.config.force_f64;
    app(&owner).try_save_audio(draft, saved.revision, 1904).unwrap();
    owner.metadata_save_tick();
    assert_eq!(owner.view.audio.save_state, AudioSaveState::Failed);
    assert_eq!(owner.view.audio.save_request, 1904);
    assert_eq!(owner.view.audio.save_attempt.unwrap().candidate, draft.saved_after(saved).unwrap());
    assert_eq!(owner.view.audio.session.saved(), saved);
    assert!(owner.view.audio.save_message.contains("SQL mirror"));
    assert!(!owner.shared.metadata_save.lock().unwrap().reserved);
    assert!(!owner.settings_writer_io_active());
    close_preserving(&mut owner, &bytes);
}
#[test]
fn unresolved_mirror_rejects_admitted_metadata_with_matching_terminal_ack() {
    let sandbox = Sandbox::new("settings-coordination-metadata");
    let mut owner = super::super::tests::owner(&sandbox);
    let bytes = unresolved_mirror(&mut owner);
    let saved = owner.view.metadata.saved.clone();
    let mut draft = saved.as_ref().clone();
    draft.artist.swap(0, 1);
    app(&owner).try_save_metadata(draft.clone(), saved.revision, 1905).unwrap();
    owner.metadata_save_tick();
    assert_eq!(owner.view.metadata.save_request, 1905);
    assert!(!owner.view.metadata.save_pending);
    assert!(!owner.view.metadata.save_durable);
    assert_eq!(owner.view.metadata.saved.as_ref(), saved.as_ref());
    assert_ne!(draft, *saved);
    assert!(owner.view.metadata.save_message.contains("SQL mirror"));
    assert!(!owner.shared.metadata_save.lock().unwrap().reserved);
    assert!(!owner.settings_writer_io_active());
    close_preserving(&mut owner, &bytes);
}
