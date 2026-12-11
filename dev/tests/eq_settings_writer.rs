use super::*;
use crate::{eq_contract::*, test_support::Sandbox};
use std::time::Instant;
fn wait(mut predicate: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !predicate() {
        assert!(Instant::now() < deadline);
        thread::yield_now();
    }
}
fn app(owner: &Owner) -> Application {
    Application {
        shared: owner.shared.clone(),
        owner: std::sync::Mutex::new((None, false)),
    }
}
#[test]
fn eq_writer_durable_first_shared_lane_and_complete_cross_field_merge() {
    let sandbox = Sandbox::new("eq-writer-merges");
    let mut owner = super::super::tests::owner(&sandbox);
    let initial = EqDocument::default()
        .apply_action(&ProfileAction::New)
        .unwrap();
    owner.initialize_eq_settings(initial.clone()).unwrap();
    let document = initial
        .apply_action(&ProfileAction::SetTargetLoudness {
            profile: initial.active_profile_id,
            target: TargetLoudness::Minus23Lufs,
        })
        .unwrap();
    let gate = owner.shared.metadata_write_gate.clone();
    let hold = gate.arm();
    owner
        .start_eq_settings_save(OperationToken::new(1).unwrap(), document.clone())
        .unwrap();
    wait(|| gate.reached.load(Ordering::Acquire));
    assert_eq!(owner.saved_eq_settings(), &initial);
    assert!(owner.take_eq_settings_save_result().is_none());
    assert!(
        owner
            .start_eq_settings_save(OperationToken::new(2).unwrap(), document.clone())
            .is_err()
    );
    owner.command(Command::Gain(0.37));
    let mut metadata = MetadataSettings::default();
    metadata.artist.swap(0, 1);
    app(&owner)
        .try_save_metadata(metadata.clone(), 1, 2)
        .unwrap();
    drop(hold);
    wait(|| {
        owner.metadata_save_tick();
        owner.view.metadata.saved.revision == 2
    });
    let reply = owner.take_eq_settings_save_result().unwrap();
    assert_eq!(reply.token.get(), 1);
    assert_eq!(reply.document_revision, document.revision);
    assert_eq!(reply.disposition, SaveDisposition::Durable);
    assert_eq!(owner.saved_eq_settings(), &document);
    let saved = settings::load_settings_owned(&sandbox.paths, &owner.installation).unwrap();
    assert_eq!(saved.eq, document);
    assert_eq!(saved.volume_percent, 37);
    assert_eq!(
        saved.metadata,
        metadata.saved_after(&MetadataSettings::default()).unwrap()
    );
    assert_eq!(saved.audio, owner.view.audio.session.saved());
    assert!(!owner.settings_outcome_uncertain());
}
#[test]
fn eq_writer_rejected_file_preserves_saved_profile_and_correction_candidate() {
    let sandbox = Sandbox::new("eq-writer-denied");
    let mut owner = super::super::tests::owner(&sandbox);
    let old = owner.saved_eq_settings().clone();
    let candidate = old.apply_action(&ProfileAction::New).unwrap();
    let bytes = br#"{"schema_version":4,"preserve":"old installation"}"#;
    std::fs::write(sandbox.paths.settings_path(), bytes).unwrap();
    owner
        .start_eq_settings_save(OperationToken::new(8).unwrap(), candidate.clone())
        .unwrap();
    wait(|| {
        owner.metadata_save_tick();
        owner.settings_writer.eq_result.is_some()
    });
    let reply = owner.take_eq_settings_save_result().unwrap();
    assert_eq!(
        reply.disposition,
        SaveDisposition::Rejected(SaveFailure::Storage)
    );
    assert_eq!(owner.saved_eq_settings(), &old);
    assert_eq!(candidate.profiles.as_slice().len(), 2);
    assert_eq!(std::fs::read(sandbox.paths.settings_path()).unwrap(), bytes);
}
#[test]
fn eq_writer_lost_ack_after_replace_resolves_by_readback_only() {
    let sandbox = Sandbox::new("eq-writer-lost-ack");
    let mut owner = super::super::tests::owner(&sandbox);
    let candidate = owner
        .saved_eq_settings()
        .apply_action(&ProfileAction::New)
        .unwrap();
    owner
        .start_eq_settings_save(OperationToken::new(9).unwrap(), candidate.clone())
        .unwrap();
    let writer = owner.settings_writer.writer.as_mut().unwrap();
    // Join the exact writer after it completes replacement, discard only its
    // reply channel and then expose channel loss to the ordinary polling path.
    writer.jobs.take();
    writer.owner.take().unwrap().join().unwrap();
    let (_, closed) = mpsc::sync_channel(1);
    writer.results = closed;
    let before = std::fs::read(sandbox.paths.settings_path()).unwrap();
    let gate = owner.shared.metadata_write_gate.clone();
    let hold = gate.arm();
    owner.metadata_save_tick();
    wait(|| gate.reached.load(Ordering::Acquire));
    assert!(owner.settings_work_pending());
    assert!(
        !owner.settings_outcome_uncertain(),
        "Lost acknowledgment is still being resolved"
    );
    drop(hold);
    wait(|| {
        owner.metadata_save_tick();
        owner.settings_writer.eq_result.is_some()
    });
    assert_eq!(
        owner.take_eq_settings_save_result().unwrap().disposition,
        SaveDisposition::Durable
    );
    assert_eq!(owner.saved_eq_settings(), &candidate);
    assert_eq!(
        std::fs::read(sandbox.paths.settings_path()).unwrap(),
        before
    );
}
#[test]
fn eq_writer_unresolved_readback_blocks_writes_and_explicit_readback_recovers_same_token() {
    let sandbox = Sandbox::new("eq-writer-uncertain");
    let mut owner = super::super::tests::owner(&sandbox);
    let initial = owner.saved_eq_settings().clone();
    let candidate = initial.apply_action(&ProfileAction::New).unwrap();
    owner
        .start_eq_settings_save(OperationToken::new(10).unwrap(), candidate.clone())
        .unwrap();
    let writer = owner.settings_writer.writer.as_mut().unwrap();
    writer.jobs.take();
    writer.owner.take().unwrap().join().unwrap();
    let valid = std::fs::read(sandbox.paths.settings_path()).unwrap();
    std::fs::write(sandbox.paths.settings_path(), b"uncertain external bytes").unwrap();
    let (_, closed) = mpsc::sync_channel(1);
    writer.results = closed;
    wait(|| {
        owner.metadata_save_tick();
        owner.settings_writer.eq_result.is_some()
    });
    let uncertain = owner.take_eq_settings_save_result().unwrap();
    assert_eq!(uncertain.disposition, SaveDisposition::Uncertain);
    assert!(owner.settings_outcome_uncertain());
    assert_eq!(owner.saved_eq_settings(), &initial);
    assert!(
        owner
            .start_eq_settings_save(OperationToken::new(11).unwrap(), candidate.clone())
            .is_err()
    );
    assert_eq!(
        std::fs::read(sandbox.paths.settings_path()).unwrap(),
        b"uncertain external bytes"
    );
    // Storage recovery is explicit fixture setup; the product only rereads it.
    std::fs::write(sandbox.paths.settings_path(), &valid).unwrap();
    let gate = owner.shared.metadata_write_gate.clone();
    let hold = gate.arm();
    owner.retry_uncertain_eq_readback().unwrap();
    wait(|| gate.reached.load(Ordering::Acquire));
    assert!(
        owner.settings_outcome_uncertain(),
        "Explicit retry must retain reported uncertainty"
    );
    assert!(owner.settings_work_pending());
    drop(hold);
    wait(|| {
        owner.metadata_save_tick();
        owner.settings_writer.eq_result.is_some()
    });
    let durable = owner.take_eq_settings_save_result().unwrap();
    assert_eq!(durable.token, uncertain.token);
    assert_eq!(durable.disposition, SaveDisposition::Durable);
    assert_eq!(owner.saved_eq_settings(), &candidate);
    assert!(!owner.settings_outcome_uncertain());
    assert_eq!(std::fs::read(sandbox.paths.settings_path()).unwrap(), valid);
}

#[test]
fn eq_writer_acknowledged_replace_then_previous_bytes_retains_original_uncertainty() {
    let sandbox = Sandbox::new("eq-writer-original-ack-conflict");
    let mut owner = super::super::tests::owner(&sandbox);
    let previous = owner.current_settings(owner.view.metadata.saved.as_ref().clone());
    settings::save_settings_owned(&sandbox.paths, &previous, &owner.installation).unwrap();
    let old = std::fs::read(sandbox.paths.settings_path()).unwrap();
    let candidate = owner.saved_eq_settings().apply_action(&ProfileAction::New).unwrap();
    let token = OperationToken::new(33).unwrap();
    owner.start_eq_settings_save(token, candidate.clone()).unwrap();
    let writer = owner.settings_writer.writer.as_mut().unwrap();
    writer.jobs.take();
    writer.owner.take().unwrap().join().unwrap();
    assert!(matches!(writer.results.try_recv().unwrap().outcome, settings::ConfirmedSave::Durable));
    let basis = writer.inflight.as_ref().unwrap().previous.clone();
    assert!(matches!(&*basis.lock().unwrap(), PreviousSettings::Known(basis) if basis.replacement_acknowledged()));
    let desired = std::fs::read(sandbox.paths.settings_path()).unwrap();
    std::fs::write(sandbox.paths.settings_path(), &old).unwrap();
    let unresolved = recovered(&mut owner);
    assert_eq!(unresolved.token, token);
    assert_eq!(unresolved.disposition, SaveDisposition::Uncertain);
    assert!(owner.settings_outcome_uncertain());
    assert!(Arc::ptr_eq(&basis, &owner.settings_writer.transaction.retained_attempt().unwrap().previous));
    assert!(owner.start_eq_settings_save(OperationToken::new(34).unwrap(), candidate.clone()).is_err());
    assert_eq!(std::fs::read(sandbox.paths.settings_path()).unwrap(), old);
    std::fs::write(sandbox.paths.settings_path(), &desired).unwrap();
    owner.retry_uncertain_eq_readback().unwrap();
    let durable = recovered(&mut owner);
    assert_eq!(durable.token, token);
    assert_eq!(durable.disposition, SaveDisposition::Durable);
    assert_eq!(owner.saved_eq_settings(), &candidate);
    assert_eq!(std::fs::read(sandbox.paths.settings_path()).unwrap(), desired);
}
#[test]
fn eq_writer_stale_ack_cannot_publish_new_document() {
    let sandbox = Sandbox::new("eq-writer-stale-ack");
    let mut owner = super::super::tests::owner(&sandbox);
    let initial = owner.saved_eq_settings().clone();
    let candidate = initial.apply_action(&ProfileAction::New).unwrap();
    owner
        .start_eq_settings_save(OperationToken::new(12).unwrap(), candidate.clone())
        .unwrap();
    let writer = owner.settings_writer.writer.as_mut().unwrap();
    writer.jobs.take();
    writer.owner.take().unwrap().join().unwrap();
    let actual = writer.results.try_recv().unwrap();
    let (sender, replies) = mpsc::sync_channel(4);
    for stale_owner in [
        WriteOwner::Eq(OperationToken::new(99).unwrap()),
        WriteOwner::Metadata(12),
        WriteOwner::Audio(12),
    ] {
        sender
            .send(WriteResult {
                timing: None,
                owner: stale_owner,
                metadata_seal: None,
                metadata: actual.metadata.clone(),
                audio: actual.audio,
                eq: actual.eq.clone(),
                playback: actual.playback,
                outcome: settings::ConfirmedSave::Durable,
            })
            .unwrap();
    }
    sender.send(actual).unwrap();
    drop(sender);
    writer.results = replies;
    for _ in 0..3 {
        owner.metadata_save_tick();
        assert_eq!(owner.saved_eq_settings(), &initial);
        assert!(owner.take_eq_settings_save_result().is_none());
        assert_eq!(
            owner.settings_writer.transaction.writing_owner(),
            Some(WriteOwner::Eq(OperationToken::new(12).unwrap()))
        );
    }
    owner.metadata_save_tick();
    assert_eq!(owner.saved_eq_settings(), &candidate);
    assert_eq!(
        owner.take_eq_settings_save_result().unwrap().token.get(),
        12
    );
}
fn stop_after_prewrite_capture(owner: &mut Owner, token: u64, candidate: EqDocument) {
    let gate = owner.shared.metadata_write_gate.clone();
    let hold = gate.arm();
    owner
        .start_eq_settings_save(OperationToken::new(token).unwrap(), candidate)
        .unwrap();
    wait(|| gate.reached.load(Ordering::Acquire));
    owner
        .settings_writer
        .writer
        .as_ref()
        .unwrap()
        .stop_before_replace
        .store(true, Ordering::Release);
    drop(hold);
    let writer = owner.settings_writer.writer.as_mut().unwrap();
    writer.jobs.take();
    assert!(
        writer.owner.take().unwrap().join().is_err(),
        "Fixture must observe the actual owner exit before recovery"
    );
    assert!(matches!(
        *writer.inflight.as_ref().unwrap().previous.lock().unwrap(),
        PreviousSettings::Known(_)
    ));
}
fn recovered(owner: &mut Owner) -> SaveResult {
    wait(|| {
        owner.metadata_save_tick();
        owner.settings_writer.eq_result.is_some()
    });
    owner.take_eq_settings_save_result().unwrap()
}
#[test]
fn eq_writer_lost_ack_exact_old_document_rejects_and_allows_next_explicit_save() {
    let sandbox = Sandbox::new("eq-lost-ack-exact-old");
    let mut owner = super::super::tests::owner(&sandbox);
    let initial = owner.saved_eq_settings().clone();
    owner.command(Command::Gain(0.39));
    let mut previous = owner.current_settings(owner.view.metadata.saved.as_ref().clone());
    previous.volume_percent = 73;
    previous.window.width = 1432;
    previous.presentation.sidebar_expanded = true;
    previous.audio.config.force_f64 = true;
    previous.metadata.artist.swap(0, 1);
    previous.metadata = previous.metadata.normalized().unwrap();
    settings::save_settings_owned(&sandbox.paths, &previous, &owner.installation).unwrap();
    let bytes = std::fs::read(sandbox.paths.settings_path()).unwrap();
    let candidate = initial.apply_action(&ProfileAction::New).unwrap();
    stop_after_prewrite_capture(&mut owner, 21, candidate.clone());
    let retained = owner
        .settings_writer
        .writer
        .as_ref()
        .unwrap()
        .inflight
        .as_ref()
        .unwrap();
    match &*retained.previous.lock().unwrap() {
        PreviousSettings::Known(basis) => {
            assert_eq!(basis.previous.semantic.as_ref(), Some(&previous))
        }
        _ => panic!("Actual complete old document was not retained"),
    }
    let result = recovered(&mut owner);
    assert_eq!(result.token.get(), 21);
    assert_eq!(
        result.disposition,
        SaveDisposition::Rejected(SaveFailure::Storage)
    );
    assert!(!owner.settings_outcome_uncertain());
    assert_eq!(owner.saved_eq_settings(), &initial);
    assert_eq!(std::fs::read(sandbox.paths.settings_path()).unwrap(), bytes);
    assert_eq!(
        settings::load_settings_owned(&sandbox.paths, &owner.installation).unwrap(),
        previous
    );
    // A fresh explicit save is permitted, and merges current fields instead of
    // replaying or restoring the obsolete pre-write snapshot.
    owner
        .start_eq_settings_save(OperationToken::new(22).unwrap(), candidate.clone())
        .unwrap();
    assert_eq!(recovered(&mut owner).disposition, SaveDisposition::Durable);
    let saved = settings::load_settings_owned(&sandbox.paths, &owner.installation).unwrap();
    assert_eq!(saved.eq, candidate);
    assert_eq!(saved.volume_percent, 39);
    assert_eq!(saved.metadata, *owner.view.metadata.saved);
    assert_eq!(saved.audio, owner.view.audio.session.saved());
}
#[test]
fn eq_writer_lost_ack_authoritatively_absent_old_file_rejects_without_creating_it() {
    let sandbox = Sandbox::new("eq-lost-ack-absent-old");
    let mut owner = super::super::tests::owner(&sandbox);
    assert!(!sandbox.paths.settings_path().exists());
    let initial = owner.saved_eq_settings().clone();
    let candidate = initial.apply_action(&ProfileAction::New).unwrap();
    stop_after_prewrite_capture(&mut owner, 23, candidate.clone());
    let result = recovered(&mut owner);
    assert_eq!(
        result.disposition,
        SaveDisposition::Rejected(SaveFailure::Storage)
    );
    assert!(!owner.settings_outcome_uncertain());
    assert_eq!(owner.saved_eq_settings(), &initial);
    assert!(
        !sandbox.paths.settings_path().exists(),
        "Recovery must not repeat replacement"
    );
    owner
        .start_eq_settings_save(OperationToken::new(24).unwrap(), candidate)
        .unwrap();
    assert_eq!(recovered(&mut owner).disposition, SaveDisposition::Durable);
}
#[test]
fn eq_writer_lost_ack_valid_third_document_stays_uncertain_then_exact_old_rejects() {
    let sandbox = Sandbox::new("eq-lost-ack-third-document");
    let mut owner = super::super::tests::owner(&sandbox);
    let initial = owner.saved_eq_settings().clone();
    let previous = owner.current_settings(owner.view.metadata.saved.as_ref().clone());
    settings::save_settings_owned(&sandbox.paths, &previous, &owner.installation).unwrap();
    // Establish the original SQL mirror before injecting the disk-only change.
    wait(|| {
        owner.metadata_save_tick();
        owner.view.fields.actions_current()
    });
    let oldbytes = std::fs::read(sandbox.paths.settings_path()).unwrap();
    let candidate = initial.apply_action(&ProfileAction::New).unwrap();
    stop_after_prewrite_capture(&mut owner, 25, candidate.clone());
    let third = Settings {
        volume_percent: 71,
        ..previous.clone()
    };
    settings::save_settings_owned(&sandbox.paths, &third, &owner.installation).unwrap();
    let thirdbytes = std::fs::read(sandbox.paths.settings_path()).unwrap();
    let result = recovered(&mut owner);
    assert_eq!(result.disposition, SaveDisposition::Uncertain);
    assert!(owner.settings_outcome_uncertain());
    assert_eq!(owner.saved_eq_settings(), &initial);
    assert_eq!(
        std::fs::read(sandbox.paths.settings_path()).unwrap(),
        thirdbytes
    );
    assert!(
        owner
            .start_eq_settings_save(OperationToken::new(26).unwrap(), candidate)
            .is_err()
    );
    owner.retry_uncertain_eq_readback().unwrap();
    assert_eq!(
        recovered(&mut owner).disposition,
        SaveDisposition::Uncertain
    );
    assert_eq!(
        std::fs::read(sandbox.paths.settings_path()).unwrap(),
        thirdbytes
    );
    // Explicit fixture storage recovery only. The product reads the original
    // retained complete basis, independent of newer UI fields.
    owner.command(Command::Gain(0.81));
    std::fs::write(sandbox.paths.settings_path(), &oldbytes).unwrap();
    owner.retry_uncertain_eq_readback().unwrap();
    let rejected = recovered(&mut owner);
    assert_eq!(rejected.token, result.token);
    assert_eq!(
        rejected.disposition,
        SaveDisposition::Rejected(SaveFailure::Storage)
    );
    assert!(!owner.settings_outcome_uncertain());
    assert_eq!(
        std::fs::read(sandbox.paths.settings_path()).unwrap(),
        oldbytes
    );
}
