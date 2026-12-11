use super::*;
use crate::test_support::Sandbox;
use std::time::Instant;

fn app(owner: &Owner) -> Application {
    Application {
        shared: owner.shared.clone(),
        owner: std::sync::Mutex::new((None, false)),
    }
}
fn wait(mut predicate: impl FnMut() -> bool) {
    let start = Instant::now();
    while !predicate() {
        assert!(start.elapsed() < Duration::from_secs(15));
        thread::yield_now();
    }
}
fn service(owner: &mut Owner) {
    owner.metadata_save_tick();
    owner.eq_tick();
}
fn status(owner: &Owner, token: c::OperationToken) -> EqOperationStatus {
    owner
        .shared
        .eq
        .lock()
        .unwrap()
        .slots
        .iter()
        .flatten()
        .find(|s| s.status.token == token)
        .unwrap()
        .status
        .clone()
}

#[test]
fn durable_ack_preserves_transport_and_sticky_errors_without_applied_claim() {
    let sandbox = Sandbox::new("eq-coordinator-durable");
    let mut owner = super::super::tests::owner(&sandbox);
    let app = app(&owner);
    let initial = owner.view.eq.saved.clone();
    let error: Arc<str> = "Existing sticky library failure".into();
    owner.view.library_failure = Some(error.clone());
    owner.view.error = Some(error.clone());
    let gate = owner.shared.metadata_write_gate.clone();
    let hold = gate.arm();
    let token = app
        .try_eq_action(c::ProfileAction::New, initial.revision)
        .unwrap();
    owner.eq_tick();
    wait(|| gate.reached.load(Ordering::Acquire));
    assert_eq!(status(&owner, token).phase, EqOperationPhase::Saving);
    assert_eq!(owner.view.eq.saved, initial);
    assert!(owner.view.eq.desired.revision > initial.revision);
    assert!(owner.view.eq.applied.is_none());
    assert_eq!(owner.epoch, 0);
    assert_eq!(owner.shared.latest_action.load(Ordering::Acquire), 0);
    assert!(app.try_take_eq_result(token).unwrap().is_none());
    drop(hold);
    wait(|| {
        service(&mut owner);
        status(&owner, token).phase == EqOperationPhase::Saved
    });
    assert_eq!(owner.view.eq.saved.profiles.as_slice().len(), 2);
    assert_eq!(
        settings::load_settings_owned(&sandbox.paths, &owner.installation)
            .unwrap()
            .eq,
        *owner.view.eq.saved
    );
    assert!(Arc::ptr_eq(owner.view.error.as_ref().unwrap(), &error));
    assert!(Arc::ptr_eq(
        owner.view.library_failure.as_ref().unwrap(),
        &error
    ));
    assert!(owner.view.eq.applied.is_none());
}

#[test]
fn four_reservations_include_unconsumed_results_and_noop_creates_no_write() {
    let sandbox = Sandbox::new("eq-coordinator-four");
    let mut owner = super::super::tests::owner(&sandbox);
    let app = app(&owner);
    let initial = owner.view.eq.saved.clone();
    let action = c::ProfileAction::SetEqEnabled {
        profile: initial.active_profile_id,
        enabled: false,
    };
    let tokens: Vec<_> = (0..c::MAX_OUTSTANDING_OPERATIONS)
        .map(|_| app.try_eq_action(action.clone(), initial.revision).unwrap())
        .collect();
    assert_eq!(
        app.try_eq_action(action.clone(), initial.revision),
        Err(CommandAdmission::Full)
    );
    owner.eq_tick();
    assert_eq!(owner.view.eq.saved, initial);
    assert!(!sandbox.paths.settings_path().exists());
    assert_eq!(
        app.try_eq_action(action.clone(), initial.revision),
        Err(CommandAdmission::Full)
    );
    assert_eq!(
        app.try_take_eq_result(tokens[0]).unwrap().unwrap().phase,
        EqOperationPhase::NoChange
    );
    let next = app.try_eq_action(action, initial.revision).unwrap();
    assert!(next > tokens[3]);
    owner.eq_tick();
    assert_eq!(status(&owner, next).phase, EqOperationPhase::NoChange);
    assert_eq!(
        app.try_take_eq_result(tokens[0]),
        Err(CommandAdmission::Invalid)
    );
}

#[test]
fn ordinary_unsent_edits_coalesce_with_all_prior_changes_and_receipts() {
    let sandbox = Sandbox::new("eq-coordinator-coalesce");
    let mut owner = super::super::tests::owner(&sandbox);
    let app = app(&owner);
    let id = owner.view.eq.saved.active_profile_id;
    let gate = owner.shared.metadata_write_gate.clone();
    let hold = gate.arm();
    let first = app
        .try_eq_action(
            c::ProfileAction::SetReplayGainMode {
                profile: id,
                mode: c::ReplayGainMode::Track,
            },
            owner.view.eq.desired.revision,
        )
        .unwrap();
    owner.eq_tick();
    wait(|| gate.reached.load(Ordering::Acquire));
    let second = app
        .try_eq_action(
            c::ProfileAction::SetPreamp {
                profile: id,
                branch: c::PreampBranch::Applied,
                value: c::PreampDb::new(2.0).unwrap(),
            },
            owner.view.eq.desired.revision,
        )
        .unwrap();
    owner.eq_tick();
    let third = app
        .try_eq_action(
            c::ProfileAction::SetTargetLoudness {
                profile: id,
                target: c::TargetLoudness::Minus23Lufs,
            },
            owner.view.eq.desired.revision,
        )
        .unwrap();
    owner.eq_tick();
    assert_eq!(status(&owner, second).phase, EqOperationPhase::Superseded);
    assert_eq!(status(&owner, third).phase, EqOperationPhase::Queued);
    assert_eq!(owner.view.eq.latest_token, Some(third));
    let expected = owner.view.eq.desired.clone();
    drop(hold);
    wait(|| {
        service(&mut owner);
        status(&owner, third).phase == EqOperationPhase::Saved
    });
    assert_eq!(status(&owner, first).phase, EqOperationPhase::Saved);
    assert_eq!(owner.view.eq.saved, expected);
    let active = owner.view.eq.saved.active_profile().unwrap();
    assert_eq!(active.rg_mode, c::ReplayGainMode::Track);
    assert_eq!(active.preamp_applied_db.get(), 2.0);
    assert_eq!(active.target_loudness, c::TargetLoudness::Minus23Lufs);
    assert_eq!(
        app.try_take_eq_result(second).unwrap().unwrap().phase,
        EqOperationPhase::Superseded
    );
}

#[test]
fn stale_operation_and_wrong_save_identity_cannot_relabel_latest_revision() {
    let sandbox = Sandbox::new("eq-coordinator-stale");
    let mut owner = super::super::tests::owner(&sandbox);
    let app = app(&owner);
    let revision = owner.view.eq.saved.revision;
    let gate = owner.shared.metadata_write_gate.clone();
    let hold = gate.arm();
    let first = app.try_eq_action(c::ProfileAction::New, revision).unwrap();
    owner.eq_tick();
    let expected = owner.view.eq.desired.revision;
    owner.eq_save_result(c::SaveResult {
        token: c::OperationToken::new(900).unwrap(),
        document_revision: expected,
        disposition: c::SaveDisposition::Durable,
    });
    owner.eq_save_result(c::SaveResult {
        token: first,
        document_revision: c::DocumentRevision::new(expected.get() + 1).unwrap(),
        disposition: c::SaveDisposition::Durable,
    });
    assert_eq!(owner.view.eq.saved.revision, revision);
    drop(hold);
    wait(|| {
        service(&mut owner);
        status(&owner, first).phase == EqOperationPhase::Saved
    });
    let second = app.try_eq_action(c::ProfileAction::New, revision).unwrap();
    owner.eq_tick();
    assert_eq!(
        status(&owner, second).failure,
        Some(c::SaveFailure::StaleRevision)
    );
    assert_eq!(owner.view.eq.saved.revision, expected);
    assert!(owner.view.eq.applied.is_none());
}

#[test]
fn rejected_storage_preserves_bytes_saved_state_and_stops_unsent_replay() {
    let sandbox = Sandbox::new("eq-coordinator-storage");
    let mut owner = super::super::tests::owner(&sandbox);
    let app = app(&owner);
    let initial = owner.view.eq.saved.clone();
    let bytes = br#"{"schema_version":4,"preserve":"original"}"#;
    std::fs::write(sandbox.paths.settings_path(), bytes).unwrap();
    let gate = owner.shared.metadata_write_gate.clone();
    let hold = gate.arm();
    let first = app
        .try_eq_action(
            c::ProfileAction::SetEqEnabled {
                profile: initial.active_profile_id,
                enabled: true,
            },
            initial.revision,
        )
        .unwrap();
    owner.eq_tick();
    let second = app
        .try_eq_action(
            c::ProfileAction::SetPreamp {
                profile: initial.active_profile_id,
                branch: c::PreampBranch::WithoutGain,
                value: c::PreampDb::new(-2.0).unwrap(),
            },
            owner.view.eq.desired.revision,
        )
        .unwrap();
    owner.eq_tick();
    drop(hold);
    wait(|| {
        service(&mut owner);
        status(&owner, first).phase == EqOperationPhase::Rejected
    });
    assert_eq!(status(&owner, second).phase, EqOperationPhase::Interrupted);
    assert_eq!(owner.view.eq.saved, initial);
    assert_eq!(owner.view.eq.desired, initial);
    assert!(owner.eq_runtime.buffer.pending().is_none());
    assert_eq!(std::fs::read(sandbox.paths.settings_path()).unwrap(), bytes);
    owner.eq_tick();
    assert_eq!(std::fs::read(sandbox.paths.settings_path()).unwrap(), bytes);
}

#[test]
fn structural_actions_wait_without_coalescing_and_use_captured_revision() {
    let sandbox = Sandbox::new("eq-coordinator-structural");
    let mut owner = super::super::tests::owner(&sandbox);
    let app = app(&owner);
    let gate = owner.shared.metadata_write_gate.clone();
    let hold = gate.arm();
    let first = app
        .try_eq_action(c::ProfileAction::New, owner.view.eq.desired.revision)
        .unwrap();
    owner.eq_tick();
    let expected = owner.view.eq.desired.revision;
    let second = app.try_eq_action(c::ProfileAction::New, expected).unwrap();
    owner.eq_tick();
    assert_eq!(status(&owner, second).phase, EqOperationPhase::Queued);
    assert_eq!(owner.view.eq.desired.revision, expected);
    drop(hold);
    wait(|| {
        service(&mut owner);
        status(&owner, second).phase == EqOperationPhase::Saved
    });
    assert_eq!(status(&owner, first).phase, EqOperationPhase::Saved);
    assert_eq!(owner.view.eq.saved.profiles.as_slice().len(), 3);
}

#[test]
fn startup_and_close_preserve_loaded_profiles_and_drain_admitted_operation() {
    let sandbox = Sandbox::new("eq-coordinator-start-close");
    let saved = c::EqDocument::default()
        .apply_action(&c::ProfileAction::New)
        .unwrap();
    settings::save_settings(
        &sandbox.paths,
        &Settings {
            eq: saved.clone(),
            volume_percent: 37,
            ..Settings::default()
        },
    )
    .unwrap();
    let app = Application::start_at(sandbox.paths.clone()).unwrap();
    wait(|| {
        app.snapshot()
            .is_some_and(|v| v.state == ApplicationState::Ready)
    });
    let snapshot = app.snapshot().unwrap();
    assert_eq!(*snapshot.eq.saved, saved);
    drop(snapshot);
    let token = app
        .try_eq_action(
            c::ProfileAction::Rename {
                profile: saved.active_profile_id,
                name: c::ProfileName::new("Retained on close").unwrap(),
            },
            saved.revision,
        )
        .unwrap();
    app.request_close();
    wait(|| app.is_finished());
    let snapshot = app.snapshot().unwrap();
    assert_eq!(
        snapshot
            .eq
            .operations
            .iter()
            .flatten()
            .find(|s| s.token == token)
            .unwrap()
            .phase,
        EqOperationPhase::Saved
    );
    assert!(snapshot.eq.applied.is_none());
    assert_eq!(
        snapshot.eq.saved.active_profile().unwrap().name.as_str(),
        "Retained on close"
    );
    let committed = snapshot.eq.saved.clone();
    drop(snapshot);
    app.join().unwrap();
    let reloaded = settings::load_settings(&sandbox.paths).unwrap();
    assert_eq!(reloaded.eq, *committed);
    assert_eq!(reloaded.volume_percent, 37);
}

#[test]
fn uncertain_protocol_retains_token_and_known_rejection_unblocks_admission() {
    // Consumer protocol control only: construct active state without a real
    // write, then feed owner replies. S owns actual lost-ACK/readback I/O tests.
    let sandbox = Sandbox::new("eq-coordinator-uncertain-protocol");
    let mut owner = super::super::tests::owner(&sandbox);
    let app = app(&owner);
    let original = owner.view.eq.saved.clone();
    let token = app
        .try_eq_action(c::ProfileAction::New, original.revision)
        .unwrap();
    let candidate = original.apply_action(&c::ProfileAction::New).unwrap();
    let revision = candidate.revision;
    owner.eq_runtime.active = Some(ActiveSave {
        token,
        candidate,
        structural: true,
    });
    owner.shared.eq.lock().unwrap().slots[0]
        .as_mut()
        .unwrap()
        .operation = None;
    owner.eq_save_result(c::SaveResult {
        token,
        document_revision: revision,
        disposition: c::SaveDisposition::Uncertain,
    });
    assert_eq!(status(&owner, token).phase, EqOperationPhase::Uncertain);
    assert!(app.try_take_eq_result(token).unwrap().is_none());
    assert_eq!(
        app.try_eq_action(c::ProfileAction::New, original.revision),
        Err(CommandAdmission::Busy)
    );
    owner.eq_save_result(c::SaveResult {
        token,
        document_revision: revision,
        disposition: c::SaveDisposition::Rejected(c::SaveFailure::Storage),
    });
    assert_eq!(owner.view.eq.saved, original);
    assert_eq!(
        app.try_take_eq_result(token).unwrap().unwrap().phase,
        EqOperationPhase::Rejected
    );
    assert!(
        app.try_eq_action(c::ProfileAction::New, original.revision)
            .is_ok()
    );
}

#[path = "eq_nonblocking_admission.rs"]
mod nonblocking;
