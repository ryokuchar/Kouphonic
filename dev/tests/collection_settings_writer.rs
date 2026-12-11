use super::*;
use crate::settings::{PlaybackPreferences, RepeatMode};
use crate::test_support::Sandbox;
use std::time::Instant;

fn wait(mut predicate: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !predicate() {
        assert!(Instant::now() < deadline);
        thread::yield_now();
    }
}
fn result(owner: &mut Owner) -> PlaybackPreferenceSaveResult {
    wait(|| {
        owner.metadata_save_tick();
        owner.settings_writer.playback_result.is_some()
    });
    owner.take_playback_preferences_save_result().unwrap()
}
fn changed() -> PlaybackPreferences {
    PlaybackPreferences {
        repeat_mode: RepeatMode::Queue,
        launch_autoplay: true,
        ..PlaybackPreferences::default()
    }
}
#[test]
fn collection_preferences_durable_lane_and_unrelated_saves_retain_loaded_values() {
    let sandbox = Sandbox::new("collection-preferences-durable");
    let mut owner = super::super::tests::owner(&sandbox);
    let loaded = Settings {
        playback: changed(),
        ..Settings::default()
    };
    settings::save_settings_owned(&sandbox.paths, &loaded, &owner.installation).unwrap();
    owner.initialize_eq_settings(loaded.eq.clone()).unwrap();
    assert_eq!(owner.saved_playback_preferences(), loaded.playback);
    assert_eq!(
        owner.current_settings(loaded.metadata.clone()).playback,
        loaded.playback
    );
    let mut draft = changed();
    draft.repeat_mode = RepeatMode::One;
    let gate = owner.shared.metadata_write_gate.clone();
    let hold = gate.arm();
    owner.start_playback_preferences_save(1, 1, draft).unwrap();
    wait(|| gate.reached.load(Ordering::Acquire));
    assert_eq!(owner.saved_playback_preferences(), loaded.playback);
    assert!(owner.take_playback_preferences_save_result().is_none());
    assert!(owner.start_playback_preferences_save(2, 1, draft).is_err());
    assert!(
        owner
            .start_eq_settings_save(
                crate::eq_contract::OperationToken::new(3).unwrap(),
                loaded.eq.clone()
            )
            .is_err()
    );
    drop(hold);
    let saved = result(&mut owner);
    assert_eq!(saved.request_id, 1);
    assert_eq!(saved.candidate.revision, 2);
    assert!(
        matches!(saved.outcome, settings::ConfirmedSave::Durable),
        "The original preference save returned {:?}",
        saved.outcome,
    );
    assert_eq!(owner.saved_playback_preferences(), saved.candidate);
    assert!(owner.start_playback_preferences_save(4, 1, draft).is_err());
    let mut metadata = loaded.metadata.clone();
    metadata.artist.swap(0, 1);
    let application = Application {
        shared: owner.shared.clone(),
        owner: std::sync::Mutex::new((None, false)),
    };
    application.try_save_metadata(metadata, 1, 5).unwrap();
    owner.metadata_save_tick();
    wait(|| {
        owner.metadata_save_tick();
        owner.view.metadata.saved.revision == 2
    });
    let actual = settings::load_settings_owned(&sandbox.paths, &owner.installation).unwrap();
    assert_eq!(actual.playback, saved.candidate);
    assert_eq!(actual.eq, loaded.eq);
}
#[test]
fn collection_preferences_rejected_old_format_preserves_bytes_and_saved_values() {
    let sandbox = Sandbox::new("collection-preferences-refusal");
    let mut owner = super::super::tests::owner(&sandbox);
    let old = owner.saved_playback_preferences();
    let bytes = br#"{"schema_version":5,"preserve":"previous installation"}"#;
    std::fs::write(sandbox.paths.settings_path(), bytes).unwrap();
    owner
        .start_playback_preferences_save(8, 1, changed())
        .unwrap();
    assert!(matches!(
        result(&mut owner).outcome,
        settings::ConfirmedSave::Rejected(_)
    ));
    assert_eq!(owner.saved_playback_preferences(), old);
    assert_eq!(std::fs::read(sandbox.paths.settings_path()).unwrap(), bytes);
}
fn lose_reply(owner: &mut Owner) {
    let writer = owner.settings_writer.writer.as_mut().unwrap();
    writer.jobs.take();
    writer.owner.take().unwrap().join().unwrap();
    let (_, closed) = mpsc::sync_channel(1);
    writer.results = closed;
}

/// Deterministic serviced-root bridge. The original Owner is driven by the test
/// thread; its real library router and retained settings writer are unchanged.
/// No desktop/audio owner is started. This type exists only in the test graph.
pub(crate) struct PreferenceRecoveryFixture {
    owner: Owner,
    facade: std::rc::Rc<Application>,
    candidate: Option<Vec<u8>>,
    pub(crate) preference_writes: usize,
    pub(crate) readbacks: usize,
}
impl Application {
    pub(crate) fn preference_recovery_fixture(sandbox: &Sandbox) -> PreferenceRecoveryFixture {
        let mut owner = super::super::tests::owner(sandbox);
        owner.publish();
        let facade = std::rc::Rc::new(Application {
            shared: owner.shared.clone(),
            owner: std::sync::Mutex::new((None, false)),
        });
        PreferenceRecoveryFixture {
            owner,
            facade,
            candidate: None,
            preference_writes: 0,
            readbacks: 0,
        }
    }
}
impl PreferenceRecoveryFixture {
    pub(crate) fn app(&self) -> std::rc::Rc<Application> {
        self.facade.clone()
    }
    pub(crate) fn queued(&self) -> usize {
        self.owner.shared.commands.lock().unwrap().len()
    }
    pub(crate) fn queued_readback(&self) -> Option<(QueueTicket, u64)> {
        self.owner
            .shared
            .commands
            .lock()
            .unwrap()
            .iter()
            .find_map(|(ticket, command)| {
                if let Command::Queue(QueueCommand::ReadbackPreferences { request_id }) = command {
                    Some((QueueTicket(*ticket), *request_id))
                } else {
                    None
                }
            })
    }
    pub(crate) fn transport_authority(&self) -> u64 {
        self.owner.shared.latest_action.load(Ordering::Acquire)
    }
    pub(crate) fn process_commands(&mut self) {
        loop {
            let command = self.owner.shared.commands.lock().unwrap().pop_front();
            let Some((ticket, command)) = command else {
                break;
            };
            self.preference_writes += usize::from(matches!(
                &command,
                Command::Queue(QueueCommand::Preferences { .. })
            ));
            self.readbacks += usize::from(matches!(
                &command,
                Command::Queue(QueueCommand::ReadbackPreferences { .. })
            ));
            self.owner.process_command(ticket, command);
        }
    }
    pub(crate) fn tick(&mut self) -> ApplicationSnapshot {
        self.process_commands();
        self.owner.view.database_generation = self.owner.library.database_generation();
        for _ in 0..4 {
            if let Some(reply) = self.owner.library.try_result() {
                self.owner.result(reply);
            } else {
                break;
            }
        }
        self.owner.metadata_save_tick();
        self.owner.collection_tick();
        self.owner.publish();
        self.facade.snapshot().unwrap()
    }
    pub(crate) fn lose_pending_reply(&mut self) {
        assert!(self.owner.view.queues.preference_pending);
        lose_reply(&mut self.owner);
        self.candidate = Some(std::fs::read(self.owner.paths.settings_path()).unwrap());
        std::fs::write(
            self.owner.paths.settings_path(),
            b"unreadable generated settings fixture",
        )
        .unwrap();
    }
    pub(crate) fn restore_candidate(&self) {
        if let Some(bytes) = &self.candidate {
            std::fs::write(self.owner.paths.settings_path(), bytes).unwrap();
        }
    }
    pub(crate) fn candidate_bytes(&self) -> &[u8] {
        self.candidate.as_deref().unwrap()
    }
    pub(crate) fn unavailable(&mut self, unavailable: bool) {
        self.owner.view.state = if unavailable {
            ApplicationState::Error
        } else {
            ApplicationState::Ready
        };
        self.owner.view.library_failure =
            unavailable.then(|| Arc::from("Injected unavailable preference backend"));
        self.owner.publish();
    }
    pub(crate) fn recover_for_teardown(&mut self) {
        self.restore_candidate();
        self.unavailable(false);
        self.process_commands();
        if let SaveTransaction::Uncertain(attempt) = &self.owner.settings_writer.transaction
            && let WriteOwner::Playback(request) = attempt.owner
        {
            // A failing test still resolves its exact retained attempt before
            // original fixture teardown; this does not satisfy its assertions.
            self.owner
                .retry_uncertain_playback_preferences_readback(request)
                .unwrap();
        }
        let deadline = Instant::now() + Duration::from_secs(15);
        while self
            .owner
            .settings_writer
            .transaction
            .writing_owner()
            .is_some()
        {
            self.tick();
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
    }
}
#[test]
fn collection_preferences_lost_reply_reads_complete_candidate_without_replacement() {
    let sandbox = Sandbox::new("collection-preferences-lost-reply");
    let mut owner = super::super::tests::owner(&sandbox);
    owner
        .start_playback_preferences_save(9, 1, changed())
        .unwrap();
    lose_reply(&mut owner);
    let bytes = std::fs::read(sandbox.paths.settings_path()).unwrap();
    let saved = result(&mut owner);
    assert_eq!(saved.request_id, 9);
    assert!(matches!(saved.outcome, settings::ConfirmedSave::Durable));
    assert_eq!(owner.saved_playback_preferences(), saved.candidate);
    assert_eq!(std::fs::read(sandbox.paths.settings_path()).unwrap(), bytes);
}
#[test]
fn collection_preferences_owner_exit_before_replace_rejects_exact_previous_document() {
    let sandbox = Sandbox::new("collection-preferences-before-replace");
    let mut owner = super::super::tests::owner(&sandbox);
    let previous = owner.current_settings(owner.view.metadata.saved.as_ref().clone());
    settings::save_settings_owned(&sandbox.paths, &previous, &owner.installation).unwrap();
    let bytes = std::fs::read(sandbox.paths.settings_path()).unwrap();
    let gate = owner.shared.metadata_write_gate.clone();
    let hold = gate.arm();
    owner
        .start_playback_preferences_save(12, 1, changed())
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
    assert!(writer.owner.take().unwrap().join().is_err());
    let rejected = result(&mut owner);
    assert_eq!(rejected.request_id, 12);
    assert!(matches!(
        rejected.outcome,
        settings::ConfirmedSave::Rejected(_)
    ));
    assert_eq!(owner.saved_playback_preferences(), previous.playback);
    assert!(!owner.settings_outcome_uncertain());
    assert_eq!(std::fs::read(sandbox.paths.settings_path()).unwrap(), bytes);
}
#[test]
fn collection_preferences_uncertain_readback_blocks_new_save_and_requires_exact_request() {
    let sandbox = Sandbox::new("collection-preferences-uncertain");
    let mut owner = super::super::tests::owner(&sandbox);
    let old = owner.saved_playback_preferences();
    owner
        .start_playback_preferences_save(10, 1, changed())
        .unwrap();
    lose_reply(&mut owner);
    let valid = std::fs::read(sandbox.paths.settings_path()).unwrap();
    std::fs::write(
        sandbox.paths.settings_path(),
        b"unreadable settings fixture",
    )
    .unwrap();
    let unresolved = result(&mut owner);
    assert!(matches!(
        unresolved.outcome,
        settings::ConfirmedSave::Uncertain(_)
    ));
    assert_eq!(owner.saved_playback_preferences(), old);
    assert!(owner.settings_outcome_uncertain());
    assert!(
        owner
            .start_playback_preferences_save(11, 1, changed())
            .is_err()
    );
    assert!(
        owner
            .retry_uncertain_playback_preferences_readback(11)
            .is_err()
    );
    std::fs::write(sandbox.paths.settings_path(), &valid).unwrap();
    owner
        .retry_uncertain_playback_preferences_readback(10)
        .unwrap();
    assert!(owner.settings_outcome_uncertain());
    let saved = result(&mut owner);
    assert_eq!(saved.request_id, unresolved.request_id);
    assert_eq!(saved.candidate, unresolved.candidate);
    assert!(matches!(saved.outcome, settings::ConfirmedSave::Durable));
    assert_eq!(owner.saved_playback_preferences(), saved.candidate);
    assert!(!owner.settings_outcome_uncertain());
    assert_eq!(std::fs::read(sandbox.paths.settings_path()).unwrap(), valid);
}
