use super::*;

use crate::test_support::Sandbox;
use std::time::Instant;

#[track_caller]
fn wait(mut f: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !f() {
        assert!(
            Instant::now() < deadline,
            "Original save/mirror did not complete"
        );
        thread::yield_now();
    }
}
fn fixture(label: &str) -> (Sandbox, Owner) {
    let sandbox = Sandbox::new(label);
    settings::save_settings(&sandbox.paths, &Settings::default()).unwrap();
    let owner = super::super::tests::owner(&sandbox);
    (sandbox, owner)
}
fn ready(owner: &mut Owner) {
    wait(|| {
        owner.metadata_save_tick();
        owner.view.fields.actions_current()
    });
    owner.publish();
}
fn app(owner: &Owner) -> Application {
    Application {
        shared: owner.shared.clone(),
        owner: std::sync::Mutex::new((None, false)),
    }
}
fn seal(owner: &Owner) -> FieldSaveSeal {
    owner.shared.metadata_save.lock().unwrap().seal.unwrap()
}
fn pending(owner: &Owner, proof: super::super::collection_router::FieldActionProof) {
    assert!(
        !owner
            .shared
            .collections
            .lock()
            .unwrap()
            .field_proof_current(Some(proof))
    );
    assert!(
        owner
            .shared
            .collections
            .lock()
            .unwrap()
            .field_save_pending()
    );
}

#[test]
fn metadata_gate_atomic_submit_noop_and_original_identity() {
    let (_sandbox, mut owner) = fixture("metadata-gate-atomic");
    ready(&mut owner);
    let app = app(&owner);
    let original = owner.view.fields.action_proof().unwrap();
    let baseline = owner.view.metadata.saved.registry().unwrap();
    assert_eq!(
        app.try_save_fields_with_proof(baseline.clone(), baseline.clone(), 0, original),
        Err(CommandAdmission::Invalid)
    );
    assert!(
        owner
            .shared
            .collections
            .lock()
            .unwrap()
            .field_proof_current(Some(original))
    );
    assert!(!owner.shared.metadata_save.lock().unwrap().reserved);
    {
        let _hold = owner.shared.collections.lock().unwrap();
        assert_eq!(
            app.try_save_fields_with_proof(baseline.clone(), baseline.clone(), 301, original),
            Err(CommandAdmission::Busy)
        );
    }
    assert!(
        owner
            .shared
            .collections
            .lock()
            .unwrap()
            .field_proof_current(Some(original))
    );
    let gate = owner.shared.metadata_write_gate.clone();
    let hold = gate.arm();
    app.try_save_fields_with_proof(baseline.clone(), baseline.clone(), 301, original)
        .unwrap();
    let first = seal(&owner);
    pending(&owner, original);
    assert!(!app.snapshot().unwrap().fields.actions_current());
    assert_eq!(
        app.try_save_fields_with_proof(baseline.clone(), baseline.clone(), 302, original),
        Err(CommandAdmission::Full)
    );
    assert_eq!(seal(&owner), first);
    wait(|| {
        owner.metadata_save_tick();
        gate.reached.load(Ordering::Acquire)
    });
    pending(&owner, original);
    drop(hold);
    ready(&mut owner);
    assert!(owner.view.metadata.save_durable);
    assert_ne!(owner.view.fields.action_proof().unwrap(), original);
    let current = owner.view.fields.action_proof().unwrap();
    // Reuse the public request number deliberately: private sequence must still differ.
    let hold = gate.arm();
    app.try_save_fields_with_proof(baseline.clone(), baseline, 301, current)
        .unwrap();
    let second = seal(&owner);
    assert_ne!(first, second);
    owner.finish_metadata_save(
        301,
        Some(first),
        Err(io::Error::other("Obsolete duplicate")),
    );
    assert_eq!(seal(&owner), second);
    pending(&owner, current);
    wait(|| {
        owner.metadata_save_tick();
        gate.reached.load(Ordering::Acquire)
    });
    drop(hold);
    ready(&mut owner);
    drop(app);
    drop(owner);
}

#[test]
fn metadata_gate_prewrite_rejection_rearms_current_ack_and_retry() {
    let (_sandbox, mut owner) = fixture("metadata-gate-reject");
    ready(&mut owner);
    let app = app(&owner);
    let original = owner.view.fields.action_proof().unwrap();
    let baseline = owner.view.metadata.saved.registry().unwrap();
    let mut wrong = baseline.clone();
    wrong.fields[1].name = "Wrong baseline".into();
    app.try_save_fields_with_proof(baseline.clone(), wrong, 311, original)
        .unwrap();
    pending(&owner, original);
    ready(&mut owner);
    assert!(!owner.view.metadata.save_durable);
    let recovered = owner.view.fields.action_proof().unwrap();
    assert_ne!(recovered, original);
    assert!(
        owner
            .shared
            .collections
            .lock()
            .unwrap()
            .field_proof_current(Some(recovered))
    );
    assert_eq!(owner.view.metadata.saved.registry().unwrap(), baseline);
    app.try_save_fields_with_proof(baseline.clone(), baseline, 312, recovered)
        .unwrap();
    ready(&mut owner);
    assert!(owner.view.metadata.save_durable);
    drop(app);
    drop(owner);
}

#[test]
fn metadata_gate_older_compatible_ack_cannot_reopen_pending_writer() {
    let (_sandbox, mut owner) = fixture("metadata-gate-older-ack");
    ready(&mut owner);
    // Start an ordinary unrelated preference write first on the sole writer.
    let mut prefs = owner.saved_playback_preferences();
    prefs.launch_autoplay = !prefs.launch_autoplay;
    let gate = owner.shared.metadata_write_gate.clone();
    let hold = gate.arm();
    owner
        .start_playback_preferences_save(320, prefs.revision, prefs)
        .unwrap();
    wait(|| gate.reached.load(Ordering::Acquire));
    eprintln!("GATE older-ack preference held");
    let app = app(&owner);
    let original = owner.view.fields.action_proof().unwrap();
    let stamp = owner.view.fields.stamp;
    let baseline = owner.view.metadata.saved.registry().unwrap();
    let mut changed = baseline.clone();
    changed.roles.artist = None;
    app.try_save_fields_with_proof(changed, baseline, 321, original)
        .unwrap();
    let original_seal = seal(&owner);
    pending(&owner, original);
    drop(hold);
    // Readback is only a discriminator that the first pass left its test gate;
    // its actual reply is still consumed below by the original owner.
    let mut held_reply=None;
    wait(|| { held_reply=owner.settings_writer.writer.as_ref().unwrap().results.try_recv().ok();held_reply.is_some() });
    let held_reply=held_reply.unwrap();
    assert!(matches!(held_reply.outcome,settings::ConfirmedSave::Durable),"Preference result: {:?}",held_reply.outcome);
    let (sender,relay)=mpsc::sync_channel(1);
    let original_receiver=std::mem::replace(&mut owner.settings_writer.writer.as_mut().unwrap().results,relay);
    sender.send(held_reply).unwrap();
    let hold = gate.arm();
    owner.metadata_save_tick();
    owner.settings_writer.writer.as_mut().unwrap().results=original_receiver;
    drop(sender);
    wait(|| {
        owner.metadata_save_tick();
        gate.reached.load(Ordering::Acquire)
    });
    eprintln!("GATE older-ack metadata held: transaction={:?} save={} message={}",owner.settings_writer.transaction.writing_owner(),owner.view.metadata.save_request,owner.view.metadata.save_message);
    wait(|| {
        owner.metadata_save_tick();
        matches!(
            owner.view.fields.document_sync,
            fields::FieldDocumentSync::Synced { .. }
        )
    });
    assert_eq!(owner.view.fields.stamp, stamp);
    eprintln!("GATE older-ack mirror consumed while sealed");
    assert_eq!(seal(&owner), original_seal);
    assert!(!owner.view.fields.actions_current());
    assert!(!app.snapshot().unwrap().fields.actions_current());
    pending(&owner, original);
    drop(hold);
    ready(&mut owner);
    eprintln!("GATE older-ack final authority ready");
    assert!(owner.view.metadata.save_durable);
    assert_eq!(
        owner.view.fields.registry.as_ref().unwrap().roles.artist,
        None
    );
    assert_eq!(owner.view.fields.stamp, stamp);
    drop(app);
    drop(owner);
}

#[test]
fn metadata_gate_rejected_owner_rearms_consumed_newer_ack() {
    let (_sandbox, mut owner) = fixture("metadata-gate-rearm-new-ack");
    ready(&mut owner);
    let mut prefs = owner.saved_playback_preferences();
    prefs.launch_autoplay = !prefs.launch_autoplay;
    let gate = owner.shared.metadata_write_gate.clone();
    let hold = gate.arm();
    owner
        .start_playback_preferences_save(325, prefs.revision, prefs)
        .unwrap();
    wait(|| gate.reached.load(Ordering::Acquire));
    let app = app(&owner);
    let original = owner.view.fields.action_proof().unwrap();
    let baseline = owner.view.metadata.saved.registry().unwrap();
    let mut draft = baseline.clone();
    draft.roles.artist = None;
    app.try_save_fields_with_proof(draft, baseline, 326, original)
        .unwrap();
    let original_seal = seal(&owner);
    drop(hold);
    let mut held_reply=None;
    wait(|| { held_reply=owner.settings_writer.writer.as_ref().unwrap().results.try_recv().ok();held_reply.is_some() });
    let held_reply=held_reply.unwrap();
    assert!(matches!(held_reply.outcome,settings::ConfirmedSave::Durable),"Preference result: {:?}",held_reply.outcome);
    let (sender,relay)=mpsc::sync_channel(1);
    let original_receiver=std::mem::replace(&mut owner.settings_writer.writer.as_mut().unwrap().results,relay);
    sender.send(held_reply).unwrap();
    let hold = gate.arm();
    owner.metadata_save_tick();
    owner.settings_writer.writer.as_mut().unwrap().results=original_receiver;
    drop(sender);
    wait(|| {
        owner.metadata_save_tick();
        gate.reached.load(Ordering::Acquire)
    });
    wait(|| {
        owner.metadata_save_tick();
        matches!(
            owner.view.fields.document_sync,
            fields::FieldDocumentSync::Synced { .. }
        )
    });
    let current_ack = owner.view.fields.registry_document.clone().unwrap();
    assert!(!owner.view.fields.actions_current());
    pending(&owner, original);
    owner
        .settings_writer
        .writer
        .as_ref()
        .unwrap()
        .stop_before_replace
        .store(true, Ordering::Release);
    drop(hold);
    ready(&mut owner);
    assert!(!owner.view.metadata.save_durable);
    assert_eq!(
        owner
            .view
            .fields
            .registry_document
            .as_ref()
            .unwrap()
            .as_ref(),
        current_ack.as_ref()
    );
    assert!(
        owner
            .view
            .fields
            .registry
            .as_ref()
            .unwrap()
            .roles
            .artist
            .is_some()
    );
    assert_ne!(owner.view.fields.action_proof().unwrap(), original);
    assert!(
        !owner
            .shared
            .collections
            .lock()
            .unwrap()
            .field_save_pending()
    );
    assert!(owner.shared.metadata_save.lock().unwrap().seal.is_none());
    let _ = original_seal;
    drop(app);
    drop(owner);
}

#[test]
fn metadata_gate_lost_ack_uncertainty_readback_retains_original_seal() {
    let (_sandbox, mut owner) = fixture("metadata-gate-uncertainty");
    ready(&mut owner);
    let previous = settings::load_settings_owned(&owner.paths, &owner.installation).unwrap();
    let app = app(&owner);
    let original = owner.view.fields.action_proof().unwrap();
    let baseline = owner.view.metadata.saved.registry().unwrap();
    let mut draft = baseline.clone();
    draft.roles.lyrics = None;
    app.try_save_fields_with_proof(draft, baseline, 331, original)
        .unwrap();
    let original_seal = seal(&owner);
    owner.metadata_save_tick();
    let writer = owner.settings_writer.writer.as_mut().unwrap();
    writer.jobs.take();
    writer.owner.take().unwrap().join().unwrap();
    let result = writer.results.try_recv().unwrap();
    assert!(matches!(result.outcome, settings::ConfirmedSave::Durable));
    assert_eq!(result.metadata_seal, Some(original_seal));
    let candidate = std::fs::read(owner.paths.settings_path()).unwrap();
    let mut third = previous;
    third.volume_percent = (third.volume_percent + 17) % 100;
    settings::save_settings_owned(&owner.paths, &third, &owner.installation).unwrap();
    wait(|| {
        owner.metadata_save_tick();
        owner.view.metadata.save_uncertain
    });
    assert_eq!(seal(&owner), original_seal);
    pending(&owner, original);
    assert_eq!(
        owner
            .settings_writer
            .transaction
            .retained_attempt()
            .unwrap()
            .metadata_seal,
        Some(original_seal)
    );
    std::fs::write(owner.paths.settings_path(), candidate).unwrap();
    app.try_readback_metadata(331).unwrap();
    ready(&mut owner);
    assert!(owner.view.metadata.save_durable);
    assert_eq!(
        owner.view.fields.registry.as_ref().unwrap().roles.lyrics,
        None
    );
    drop(app);
    drop(owner);
}

#[test]
fn metadata_gate_definite_storage_rejection_preserves_and_recovers_after_current_ack() {
    let (_sandbox, mut owner) = fixture("metadata-gate-storage-reject");
    ready(&mut owner);
    let original = owner.view.fields.action_proof().unwrap();
    let app = app(&owner);
    let baseline = owner.view.metadata.saved.registry().unwrap();
    let gate = owner.shared.metadata_write_gate.clone();
    let hold = gate.arm();
    app.try_save_fields_with_proof(baseline.clone(), baseline, 341, original)
        .unwrap();
    wait(|| {
        owner.metadata_save_tick();
        gate.reached.load(Ordering::Acquire)
    });
    let good = std::fs::read(owner.paths.settings_path()).unwrap();
    std::fs::write(owner.paths.settings_path(), b"invalid existing document").unwrap();
    drop(hold);
    wait(|| {
        owner.metadata_save_tick();
        owner.view.metadata.save_request == 341 && !owner.view.metadata.save_pending
    });
    assert!(!owner.view.metadata.save_durable);
    assert!(!owner.view.fields.actions_current());
    assert_eq!(
        std::fs::read(owner.paths.settings_path()).unwrap(),
        b"invalid existing document"
    );
    assert!(
        !owner
            .shared
            .collections
            .lock()
            .unwrap()
            .field_save_pending()
    );
    std::fs::write(owner.paths.settings_path(), good).unwrap();
    // Explicitly admit the now-current actual document through the original field owner.
    let actual = settings::load_settings_owned(&owner.paths, &owner.installation).unwrap();
    owner.fields_saved(actual);
    ready(&mut owner);
    assert_ne!(owner.view.fields.action_proof().unwrap(), original);
    drop(app);
    drop(owner);
}

#[test]
fn metadata_gate_close_consumes_original_save_without_fresh_reopening() {
    let (_sandbox, mut owner) = fixture("metadata-gate-close");
    ready(&mut owner);
    let app = app(&owner);
    let original = owner.view.fields.action_proof().unwrap();
    let baseline = owner.view.metadata.saved.registry().unwrap();
    app.try_save_fields_with_proof(baseline.clone(), baseline, 351, original)
        .unwrap();
    pending(&owner, original);
    app.request_close();
    owner.run();
    assert!(owner.view.shutdown_error.is_none());
    assert!(!owner.view.fields.actions_current());
    assert!(
        !owner
            .shared
            .collections
            .lock()
            .unwrap()
            .field_save_pending()
    );
    drop(app);
    drop(owner);
}
