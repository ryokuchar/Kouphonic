//! Original writer/complete-document Audio uncertainty and acknowledgment faults.
//! Changes to disposable disk documents below are explicit fixture setup.
use super::*;
use crate::test_support::Sandbox;
use std::time::Instant;

fn wait(mut condition: impl FnMut() -> bool) {
    let start = Instant::now();
    while !condition() {
        assert!(start.elapsed() < Duration::from_secs(15));
        thread::yield_now();
    }
}
fn app(owner: &Owner) -> Application {
    Application { shared: owner.shared.clone(), owner: std::sync::Mutex::new((None, false)) }
}
fn draft(owner: &Owner) -> settings::AudioSettings {
    let mut draft = owner.view.audio.session.saved();
    draft.config.force_f64 = !draft.config.force_f64;
    draft
}
fn written(owner: &mut Owner) -> WriteResult {
    let writer = owner.settings_writer.writer.as_mut().unwrap();
    writer.jobs.take();
    writer.owner.take().unwrap().join().unwrap();
    let reply = writer.results.try_recv().unwrap();
    assert!(matches!(reply.outcome, settings::ConfirmedSave::Durable));
    reply
}
fn requeue(owner: &mut Owner, reply: WriteResult) {
    let (sender, results) = mpsc::sync_channel(1);
    sender.send(reply).unwrap();
    drop(sender);
    owner.settings_writer.writer.as_mut().unwrap().results = results;
}
#[test]
fn a1_actual_uncertain_audio_retains_request_and_write_reservation() {
    let sandbox = Sandbox::new("a1-original-uncertain");
    let mut owner = super::super::tests::owner(&sandbox);
    let client = app(&owner);
    let original = owner.view.audio.session.saved();
    let previous = owner.current_settings(owner.view.metadata.saved.as_ref().clone());
    settings::save_settings_owned(&sandbox.paths, &previous, &owner.installation).unwrap();
    client.try_save_audio(draft(&owner), original.revision, 101).unwrap();
    owner.metadata_save_tick();
    let _reply = written(&mut owner);
    let candidate = std::fs::read(sandbox.paths.settings_path()).unwrap();
    let mut third = previous;
    third.volume_percent = (third.volume_percent + 17) % 100;
    settings::save_settings_owned(&sandbox.paths, &third, &owner.installation).unwrap();
    let bytes = std::fs::read(sandbox.paths.settings_path()).unwrap();
    assert_ne!(bytes, candidate);
    wait(|| {
        owner.metadata_save_tick();
        matches!(owner.settings_writer.transaction, SaveTransaction::Uncertain(_))
    });
    assert_eq!(owner.view.audio.save_request, 101);
    assert_eq!(owner.view.audio.session.saved(), original);
    assert!(owner.view.audio.save_pending, "Unresolved Audio request must remain pending, not terminal rejection");
    assert!(owner.shared.metadata_save.lock().unwrap().reserved, "Uncertainty must retain the shared replacement reservation");
    assert!(owner.view.audio.save_message.contains("unresolved"));
    assert!(!owner.view.audio.save_message.contains("not saved"));
    assert_eq!(std::fs::read(sandbox.paths.settings_path()).unwrap(), bytes);
}
#[test]
fn a1_actual_durable_ack_fault_retains_known_commit_and_write_fence() {
    let sandbox = Sandbox::new("a1-original-post-durable");
    let mut owner = super::super::tests::owner(&sandbox);
    let client = app(&owner);
    let original = owner.view.audio.session.saved();
    let submitted = draft(&owner);
    client.try_save_audio(submitted, original.revision, 102).unwrap();
    owner.metadata_save_tick();
    let reply = written(&mut owner);
    let bytes = std::fs::read(sandbox.paths.settings_path()).unwrap();
    assert_eq!(reply.audio.config, submitted.config);
    assert_eq!(settings::load_settings_owned(&sandbox.paths, &owner.installation).unwrap().audio, reply.audio);
    client.test_fail_next_audio_ack();
    requeue(&mut owner, reply);
    owner.metadata_save_tick();
    assert_eq!(owner.view.audio.session.saved(), original);
    assert!(!owner.view.audio.save_pending, "Known-commit synchronization fault is quiescent");
    assert!(owner.shared.metadata_save.lock().unwrap().reserved, "Known commitment with failed local acknowledgment must retain every-write fence");
    assert!(owner.view.audio.save_message.contains("saved on disk"));
    assert!(!owner.view.audio.save_message.contains("not saved"));
    assert_eq!(std::fs::read(sandbox.paths.settings_path()).unwrap(), bytes);
    assert_eq!(owner.view.audio.save_state, AudioSaveState::CommittedButUnsynchronized);
    assert_eq!(owner.settings_write_block_reason(), Some(SettingsWriteBlock::AudioCommittedButUnsynchronized));
    assert!(!owner.settings_outcome_uncertain());
    assert!(owner.settings_writer.transaction.writing_owner().is_none());
    assert_eq!(client.try_readback_audio(102), Err(CommandAdmission::Invalid));
    assert_eq!(client.try_save_audio(submitted, original.revision, 103), Err(CommandAdmission::Full));
    assert_eq!(client.try_save_metadata(settings::MetadataSettings::default(), 1, 104), Err(CommandAdmission::Full));
    assert!(owner.start_playback_preferences_save(105, 1, settings::PlaybackPreferences::default()).is_err());
    assert!(owner.start_eq_settings_save(crate::eq_contract::OperationToken::new(106).unwrap(), owner.saved_eq_settings().clone()).is_err());
    let basis = match &owner.settings_writer.transaction {
        SaveTransaction::CommittedButUnsynchronized(fault) => {
            assert_eq!(fault.receipt, owner.view.audio.save_attempt.unwrap());
            assert_eq!(fault.attempt.settings.audio.config, submitted.config);
            fault.attempt.previous.clone()
        }
        _ => panic!("Known commitment lost its retained transaction"),
    };
    // A successful actual mirror must not retire this independent write fence.
    wait(|| { owner.metadata_save_tick(); !owner.fields_pending()
        && matches!(owner.view.fields.document_sync, fields::FieldDocumentSync::Synced { .. }) });
    assert_eq!(owner.settings_write_block_reason(), Some(SettingsWriteBlock::AudioCommittedButUnsynchronized));
    assert!(Arc::ptr_eq(&basis, &owner.settings_writer.transaction.retained_attempt().unwrap().previous));
    client.request_close();
    owner.run();
    assert_eq!(owner.view.state, ApplicationState::Closed);
    assert!(owner.view.shutdown_error.as_ref().unwrap().contains("saved on disk"));
    assert_eq!(std::fs::read(sandbox.paths.settings_path()).unwrap(), bytes);
}

struct Uncertain {
    owner: Box<Owner>,
    client: Application,
    old: Vec<u8>,
    candidate: Vec<u8>,
    third: Vec<u8>,
    basis: Arc<Mutex<PreviousSettings>>,
    sandbox: Sandbox,
}
impl Uncertain {
    fn new() -> Self {
        let sandbox = Sandbox::new("a1-original-request-readback");
        let mut owner = Box::new(super::super::tests::owner(&sandbox));
        let client = app(&owner);
        let previous = owner.current_settings(owner.view.metadata.saved.as_ref().clone());
        settings::save_settings_owned(&sandbox.paths, &previous, &owner.installation).unwrap();
        let old = std::fs::read(sandbox.paths.settings_path()).unwrap();
        client.try_save_audio(draft(&owner), 1, 201).unwrap();
        owner.metadata_save_tick();
        let basis = owner.settings_writer.writer.as_ref().unwrap().inflight.as_ref().unwrap().previous.clone();
        let _reply = written(&mut owner);
        let candidate = std::fs::read(sandbox.paths.settings_path()).unwrap();
        let mut different = previous;
        different.volume_percent = (different.volume_percent + 23) % 100;
        settings::save_settings_owned(&sandbox.paths, &different, &owner.installation).unwrap();
        let third = std::fs::read(sandbox.paths.settings_path()).unwrap();
        wait(|| { owner.metadata_save_tick(); owner.view.audio.save_state == AudioSaveState::Uncertain });
        assert!(Arc::ptr_eq(&basis, &owner.settings_writer.transaction.retained_attempt().unwrap().previous));
        Self { owner, client, old, candidate, third, basis, sandbox }
    }
    fn check(&mut self) -> AudioReadbackTicket {
        let old_worker = self.owner.settings_writer.writer.as_ref().unwrap().owner.as_ref().unwrap().thread().id();
        self.owner.settings_writer.writer.as_ref().unwrap().stop_before_replace.store(true, Ordering::Release);
        let gate = self.owner.shared.metadata_write_gate.clone();
        let hold = gate.arm();
        let ticket = self.client.try_readback_audio(201).unwrap();
        assert_eq!(self.client.try_readback_audio(201), Err(CommandAdmission::Invalid));
        self.owner.metadata_save_tick();
        wait(|| gate.reached.load(Ordering::Acquire));
        assert_eq!(self.owner.view.audio.save_state, AudioSaveState::Checking);
        assert_eq!(self.owner.view.audio.check_epoch, ticket.check_epoch);
        assert_eq!(old_worker, self.owner.settings_writer.writer.as_ref().unwrap().owner.as_ref().unwrap().thread().id());
        assert!(Arc::ptr_eq(&self.basis, &self.owner.settings_writer.transaction.retained_attempt().unwrap().previous));
        drop(hold);
        wait(|| { self.owner.metadata_save_tick(); self.owner.view.audio.save_state != AudioSaveState::Checking });
        ticket
    }
}
#[test]
fn a1_original_request_candidate_resolves_but_prior_conflicts_with_successful_ack() {
    for destination in ["third", "candidate", "prior"] {
        let mut fixture = Uncertain::new();
        assert_eq!(fixture.client.try_readback_audio(0), Err(CommandAdmission::Invalid));
        assert_eq!(fixture.client.try_readback_audio(202), Err(CommandAdmission::Invalid));
        assert_eq!(fixture.client.try_readback_metadata(201), Err(CommandAdmission::Invalid));
        let selected = match destination { "candidate" => fixture.candidate.clone(), "prior" => fixture.old.clone(), _ => fixture.third.clone() };
        std::fs::write(fixture.sandbox.paths.settings_path(), &selected).unwrap();
        let expected = match destination { "candidate" => AudioSaveState::Committed, _ => AudioSaveState::Uncertain };
        fixture.check();
        assert_eq!(fixture.owner.view.audio.save_state, expected);
        assert_eq!(std::fs::read(fixture.sandbox.paths.settings_path()).unwrap(), selected);
        assert!(fixture.owner.view.audio.session.active().is_none());
        assert!(fixture.owner.playback.is_none() && fixture.owner.pending_start.is_none());
        assert_eq!(fixture.owner.view.transport_epoch, 0);
        if destination != "candidate" {
            assert_eq!(fixture.check().check_epoch, 2);
            assert_eq!(fixture.owner.view.audio.save_state, AudioSaveState::Uncertain);
        } else {
            assert!(!fixture.owner.shared.metadata_save.lock().unwrap().reserved);
            assert_eq!(fixture.client.try_readback_audio(201), Err(CommandAdmission::Invalid));
            assert_eq!(fixture.client.try_save_audio(draft(&fixture.owner), fixture.owner.view.audio.session.saved().revision, 201), Err(CommandAdmission::Superseded));
        }
    }
}

#[test]
fn bypass_raw_candidate_semantics_in_different_bytes_stays_original_uncertain_request() {
    let mut fixture = Uncertain::new();
    let parsed: settings::Settings = serde_json::from_slice(&fixture.candidate).unwrap();
    let third = serde_json::to_vec(&parsed).unwrap();
    assert_ne!(third, fixture.candidate);
    std::fs::write(fixture.sandbox.paths.settings_path(), &third).unwrap();
    fixture.check();
    assert_eq!(fixture.owner.view.audio.save_state, AudioSaveState::Uncertain);
    assert!(fixture.owner.shared.metadata_save.lock().unwrap().reserved);
    assert!(Arc::ptr_eq(&fixture.basis, &fixture.owner.settings_writer.transaction.retained_attempt().unwrap().previous));
    assert_eq!(std::fs::read(fixture.sandbox.paths.settings_path()).unwrap(), third);
    std::fs::write(fixture.sandbox.paths.settings_path(), &fixture.candidate).unwrap();
    fixture.check();
    assert_eq!(fixture.owner.view.audio.save_state, AudioSaveState::Committed);
    assert!(!fixture.owner.shared.metadata_save.lock().unwrap().reserved);
}
#[test]
fn a1_committed_fault_fallback_drop_preserves_candidate_and_reports_shutdown() {
    let sandbox = Sandbox::new("a1-fault-fallback");
    let mut owner = super::super::tests::owner(&sandbox);
    let client = app(&owner);
    client.test_fail_next_audio_ack();
    client.try_save_audio(draft(&owner), 1, 301).unwrap();
    owner.metadata_save_tick();
    wait(|| { owner.metadata_save_tick(); owner.view.audio.save_state == AudioSaveState::CommittedButUnsynchronized });
    let candidate = std::fs::read(sandbox.paths.settings_path()).unwrap();
    drop(owner);
    let final_view = client.snapshot().unwrap();
    assert_eq!(final_view.audio.save_state, AudioSaveState::CommittedButUnsynchronized);
    assert!(final_view.shutdown_error.as_ref().unwrap().contains("saved on disk"));
    assert_eq!(final_view.error, final_view.shutdown_error);
    assert_eq!(std::fs::read(sandbox.paths.settings_path()).unwrap(), candidate);
}

#[test]
fn a1_readback_unknown_basis_and_unreadable_document_never_repeat_replacement() {
    let mut fixture = Uncertain::new();
    let path = fixture.sandbox.paths.settings_path().to_path_buf();
    let backup = path.with_extension("fixture-retained");
    std::fs::rename(&path, &backup).unwrap();
    std::fs::create_dir(&path).unwrap();
    fixture.check();
    assert_eq!(fixture.owner.view.audio.save_state, AudioSaveState::Uncertain);
    assert!(path.is_dir());
    assert_eq!(std::fs::read(&backup).unwrap(), fixture.third);
    std::fs::remove_dir(&path).unwrap();
    std::fs::rename(&backup, &path).unwrap();
    *fixture.basis.lock().unwrap() = PreviousSettings::Unknown;
    std::fs::write(&path, &fixture.candidate).unwrap();
    fixture.check();
    assert_eq!(fixture.owner.view.audio.save_state, AudioSaveState::Uncertain);
    assert_eq!(std::fs::read(&path).unwrap(), fixture.candidate);
    assert!(fixture.owner.shared.metadata_save.lock().unwrap().reserved);
}

#[test]
fn a1_admitted_check_drains_on_close_and_new_check_is_refused_after_close() {
    let mut fixture = Uncertain::new();
    std::fs::write(fixture.sandbox.paths.settings_path(), &fixture.candidate).unwrap();
    fixture.client.try_readback_audio(201).unwrap();
    fixture.client.request_close();
    assert_eq!(fixture.client.try_readback_audio(201), Err(CommandAdmission::Closed));
    fixture.owner.run();
    assert_eq!(fixture.owner.view.state, ApplicationState::Closed);
    assert_eq!(fixture.owner.view.audio.save_state, AudioSaveState::Committed);
    assert_eq!(fixture.owner.view.audio.session.saved().config.force_f64, true);
    assert!(fixture.owner.view.shutdown_error.is_none());
}

#[test]
fn a1_absent_original_document_is_known_rejection_without_replacement_replay() {
    let sandbox = Sandbox::new("a1-absent-prior");
    let mut owner = super::super::tests::owner(&sandbox);
    let client = app(&owner);
    assert!(!sandbox.paths.settings_path().exists());
    let gate = owner.shared.metadata_write_gate.clone();
    let hold = gate.arm();
    client.try_save_audio(draft(&owner), 1, 401).unwrap();
    owner.metadata_save_tick();
    wait(|| gate.reached.load(Ordering::Acquire));
    owner.settings_writer.writer.as_ref().unwrap().stop_before_replace.store(true, Ordering::Release);
    drop(hold);
    let writer = owner.settings_writer.writer.as_mut().unwrap();
    writer.jobs.take();
    assert!(writer.owner.take().unwrap().join().is_err(), "Actual original owner must exit before recovery");
    assert!(matches!(&*writer.inflight.as_ref().unwrap().previous.lock().unwrap(), PreviousSettings::Known(basis) if basis.previous.semantic.is_none()));
    wait(|| { owner.metadata_save_tick(); owner.view.audio.save_state == AudioSaveState::Failed });
    assert!(!sandbox.paths.settings_path().exists());
    assert_eq!(owner.view.audio.session.saved().revision, 1);
    assert!(!owner.shared.metadata_save.lock().unwrap().reserved);
}

#[test]
fn a1_wrong_owner_and_altered_candidate_cannot_retire_current_audio_attempt() {
    let sandbox = Sandbox::new("a1-stale-owner");
    let mut owner = super::super::tests::owner(&sandbox);
    let client = app(&owner);
    client.try_save_audio(draft(&owner), 1, 402).unwrap();
    owner.metadata_save_tick();
    let actual = written(&mut owner);
    let (sender, replies) = mpsc::sync_channel(5);
    for wrong in [WriteOwner::Audio(403), WriteOwner::Metadata(402),
        WriteOwner::Eq(crate::eq_contract::OperationToken::new(402).unwrap()), WriteOwner::Audio(402)] {
        let mut audio = actual.audio;
        if wrong == WriteOwner::Audio(402) { audio.config.force_f64 = !audio.config.force_f64; }
        sender.send(WriteResult { timing: None, owner: wrong, metadata_seal: None,
            metadata: actual.metadata.clone(), audio, eq: actual.eq.clone(), playback: actual.playback,
            outcome: settings::ConfirmedSave::Durable }).unwrap();
    }
    sender.send(actual).unwrap();
    drop(sender);
    owner.settings_writer.writer.as_mut().unwrap().results = replies;
    for _ in 0..4 {
        owner.metadata_save_tick();
        assert_eq!(owner.view.audio.save_state, AudioSaveState::Pending);
        assert_eq!(owner.view.audio.session.saved().revision, 1);
        assert!(owner.shared.metadata_save.lock().unwrap().reserved);
    }
    owner.metadata_save_tick();
    assert_eq!(owner.view.audio.save_state, AudioSaveState::Committed);
    assert_eq!(owner.view.audio.session.saved().revision, 2);
}

#[test]
fn a1_queued_eq_actual_durable_ack_fault_close_joins_original_and_preserves_bytes() {
    let sandbox = Arc::new(Sandbox::new("a1-queued-eq-close"));
    let child_sandbox = sandbox.clone();
    let (send, receive) = mpsc::sync_channel(1);
    let original = thread::spawn(move || {
        let mut owner = super::super::tests::owner(&child_sandbox);
        let client = app(&owner);
        // Synthetic existing session capture is a preservation control only;
        // it establishes no native Applied/audio observation.
        let captured = owner.view.audio.session.begin_explicit().unwrap();
        owner.view.audio.session.acknowledge_applied(captured).unwrap();
        let saved = owner.view.audio.session.saved();
        let active = owner.view.audio.session.active();
        let eq_saved = owner.view.eq.saved.clone();
        client.try_save_audio(draft(&owner), saved.revision, 601).unwrap();
        owner.metadata_save_tick();
        let token = client.try_eq_action(crate::eq_contract::ProfileAction::New, eq_saved.revision).unwrap();
        owner.eq_tick();
        assert!(owner.view.eq.operations.iter().flatten().any(|s| s.token == token && s.phase == eq::EqOperationPhase::Queued));
        let original_writer = owner.settings_writer.writer.as_ref().unwrap().owner.as_ref().unwrap().thread().id();
        let mut reply = None;
        wait(|| {
            reply = owner.settings_writer.writer.as_ref().unwrap().results.try_recv().ok();
            reply.is_some()
        });
        let reply = reply.unwrap();
        assert!(matches!(reply.outcome, settings::ConfirmedSave::Durable));
        let candidate = std::fs::read(child_sandbox.paths.settings_path()).unwrap();
        assert_eq!(settings::load_settings_owned(&child_sandbox.paths, &owner.installation).unwrap().audio, reply.audio);
        client.test_fail_next_audio_ack();
        requeue(&mut owner, reply);
        owner.metadata_save_tick();
        assert_eq!(owner.view.audio.save_state, AudioSaveState::CommittedButUnsynchronized);
        assert_eq!(owner.view.audio.session.saved(), saved);
        assert_eq!(owner.view.audio.session.active(), active);
        assert_eq!(owner.view.eq.saved, eq_saved);
        assert!(!owner.settings_outcome_uncertain());
        assert!(owner.view.eq.operations.iter().flatten().any(|s| s.token == token && s.phase == eq::EqOperationPhase::Queued));
        let receipt = owner.view.audio.save_attempt;
        send.send((owner.shared.clone(), candidate.clone())).unwrap();
        owner.run();
        assert_eq!(owner.view.state, ApplicationState::Closed);
        assert_eq!(owner.view.audio.save_attempt, receipt);
        assert_eq!(owner.view.audio.session.saved(), saved);
        assert_eq!(owner.view.eq.saved, eq_saved);
        assert!(owner.settings_writer.writer.is_none(), "Original settings writer must be joined and removed");
        assert_eq!(owner.view.audio.save_state, AudioSaveState::CommittedButUnsynchronized);
        let status = owner.view.eq.operations.iter().flatten().find(|s| s.token == token).unwrap();
        assert_eq!(status.phase, eq::EqOperationPhase::Interrupted);
        assert!(status.message.contains("saved on disk"));
        assert!(!owner.settings_outcome_uncertain());
        assert!(owner.shared.metadata_save.lock().unwrap().reserved);
        assert_eq!(std::fs::read(child_sandbox.paths.settings_path()).unwrap(), candidate);
        assert!(owner.view.shutdown_error.as_ref().unwrap().contains("saved on disk"));
        assert_ne!(original_writer, thread::current().id());
    });
    let (shared, candidate) = receive.recv_timeout(Duration::from_secs(15)).unwrap();
    let application = Application { shared, owner: std::sync::Mutex::new((Some(original), false)) };
    let outcome = application.join();
    assert!(matches!(outcome, Err(ApplicationCloseError::Shutdown(ref text)) if text.contains("saved on disk")), "Strict original application join: {outcome:?}");
    assert_eq!(std::fs::read(sandbox.paths.settings_path()).unwrap(), candidate);
}
