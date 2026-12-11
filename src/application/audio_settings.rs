//! Audio Save shares the whole-document settings writer and reservation, never the
//! transport command queue. Applied capture follows actual native Start.
use super::*;
use crate::settings::audio::{AudioSession, AudioSettings};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AudioSaveState {
    #[default]
    Idle,
    Pending,
    Uncertain,
    Checking,
    Committed,
    Failed,
    CommittedButUnsynchronized,
}
impl AudioSaveState {
    pub fn storage_unresolved(self) -> bool {
        matches!(self, Self::Pending | Self::Uncertain | Self::Checking)
    }
    pub fn editor_locked(self) -> bool {
        self.storage_unresolved() || self == Self::CommittedButUnsynchronized
    }
    pub fn retires_submission(self) -> bool {
        matches!(self, Self::Committed | Self::Failed)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioSaveAttempt {
    pub request_id: u64,
    pub expected_revision: u64,
    pub baseline: AudioSettings,
    pub candidate: AudioSettings,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioReadbackTicket {
    pub request_id: u64,
    pub check_epoch: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SettingsApplyTarget<R> {
    pub revision: R,
    pub generation: u64,
    pub source_session: u64,
    pub transport_action: u64,
}
pub type AudioApplyTarget = SettingsApplyTarget<u64>;
pub type EqApplyTarget = SettingsApplyTarget<crate::eq_contract::DocumentRevision>;
impl<R> SettingsApplyTarget<R> {
    pub(super) fn with_revision<T>(self, revision: T) -> SettingsApplyTarget<T> {
        SettingsApplyTarget {
            revision,
            generation: self.generation,
            source_session: self.source_session,
            transport_action: self.transport_action,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SettingsRestart {
    Audio(AudioApplyTarget),
    Equalizer(EqApplyTarget),
}
impl SettingsRestart {
    pub(super) fn origin(self) -> SettingsApplyTarget<()> {
        match self {
            Self::Audio(target) => target.with_revision(()),
            Self::Equalizer(target) => target.with_revision(()),
        }
    }
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Audio(_) => "Audio settings",
            Self::Equalizer(_) => "EQ settings",
        }
    }
}

#[derive(Clone, Debug)]
pub struct AudioPresentation {
    pub session: AudioSession,
    pub save_request: u64,
    pub save_pending: bool,
    pub save_state: AudioSaveState,
    pub save_attempt: Option<AudioSaveAttempt>,
    pub check_epoch: u64,
    pub save_message: Arc<str>,
    pub active_source: Arc<str>,
    pub apply_target: Option<AudioApplyTarget>,
    pub applying_revision: Option<u64>,
}
impl Default for AudioPresentation {
    fn default() -> Self {
        Self {
            session: AudioSession::default(),
            save_request: 0,
            save_pending: false,
            save_state: AudioSaveState::Idle,
            save_attempt: None,
            check_epoch: 0,
            save_message: "Save affects the next explicit Play or Resume.".into(),
            active_source: "No active decoder or output plan.".into(),
            apply_target: None,
            applying_revision: None,
        }
    }
}
impl Application {
    pub fn try_apply_audio(&self, target: AudioApplyTarget) -> Result<(), CommandAdmission> {
        self.admit_command(Command::ApplyAudio(target), true).map(|_| ())
    }

    /// Admission is bounded and nonblocking. Only the matching snapshot response
    /// after the shared writer succeeds acknowledges durable Save.
    pub fn try_save_audio(
        &self,
        draft: AudioSettings,
        expected: u64,
        request_id: u64,
    ) -> Result<(), CommandAdmission> {
        if request_id == 0 || draft.validate().is_err() {
            return Err(CommandAdmission::Invalid);
        }
        let mut slot = self
            .shared
            .metadata_save
            .try_lock()
            .map_err(|_| CommandAdmission::Busy)?;
        if self.shared.closing.load(Ordering::Acquire) {
            return Err(CommandAdmission::Closed);
        }
        if slot.reserved {
            return Err(CommandAdmission::Full);
        }
        if request_id <= slot.audio_high_water {
            return Err(CommandAdmission::Superseded);
        }
        slot.reserved = true;
        slot.audio_high_water = request_id;
        slot.audio = Some(settings_writer::AudioReservation {
            id: request_id,
            phase: settings_writer::AudioReservationPhase::Writing,
            check_epoch: 0,
        });
        slot.pending = Some(settings_writer::SaveRequest::Audio {
            draft,
            expected,
            id: request_id,
        });
        self.shared.wake.notify_one();
        Ok(())
    }
    /// Read only the same retained complete attempt. Never resubmit replacement.
    pub fn try_readback_audio(&self, request_id: u64) -> Result<AudioReadbackTicket, CommandAdmission> {
        let mut slot = self.shared.metadata_save.try_lock().map_err(|_| CommandAdmission::Busy)?;
        if self.shared.closing.load(Ordering::Acquire) { return Err(CommandAdmission::Closed); }
        let reservation = slot.audio.as_mut().filter(|a| a.id == request_id && request_id != 0
            && a.phase == settings_writer::AudioReservationPhase::Uncertain)
            .ok_or(CommandAdmission::Invalid)?;
        let epoch = reservation.check_epoch.checked_add(1).ok_or(CommandAdmission::Invalid)?;
        reservation.check_epoch = epoch;
        reservation.phase = settings_writer::AudioReservationPhase::CheckQueued;
        let ticket = AudioReadbackTicket { request_id, check_epoch: epoch };
        drop(slot);
        self.shared.wake.notify_one();
        Ok(ticket)
    }
    #[cfg(test)]
    pub(crate) fn test_fail_next_audio_ack(&self) {
        self.shared.metadata_save.lock().unwrap().audio_ack_fault = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::Sandbox;
    fn app(owner: &Owner) -> Application {
        Application {
            shared: owner.shared.clone(),
            owner: std::sync::Mutex::new((None, false)),
        }
    }
    fn finish_save(owner: &mut Owner) {
        let start = std::time::Instant::now();
        while owner.view.audio.save_pending {
            owner.metadata_save_tick();
            thread::yield_now();
            assert!(start.elapsed() < Duration::from_secs(15));
        }
    }
    #[test]
    fn audio_settings_shared_writer_ack_close_metadata_and_no_transport_intent() {
        let sandbox = Sandbox::new("audio-save-ack");
        let mut owner = super::super::tests::owner(&sandbox);
        let app = app(&owner);
        let gate = owner.shared.metadata_write_gate.clone();
        let hold = gate.arm();
        let mut draft = AudioSettings::default();
        draft.config.force_f64 = true;
        app.try_save_audio(draft, 1, 41).unwrap();
        assert_eq!(
            app.try_save_metadata(settings::MetadataSettings::default(), 1, 42),
            Err(CommandAdmission::Full)
        );
        owner.metadata_save_tick();
        let start = std::time::Instant::now();
        while !gate.reached.load(Ordering::Acquire) {
            thread::yield_now();
            assert!(start.elapsed() < Duration::from_secs(15));
        }
        assert_eq!(owner.view.audio.session.saved().revision, 1);
        assert!(owner.view.audio.save_pending);
        assert_eq!(owner.view.transport_epoch, 0);
        assert!(owner.shared.commands.lock().unwrap().is_empty());
        assert!(owner.source.is_none());
        assert!(owner.playback.is_none());
        assert!(owner.pending_start.is_none());
        drop(hold);
        finish_save(&mut owner);
        assert_eq!(owner.view.audio.session.saved().revision, 2);
        assert!(owner.view.audio.session.active().is_none());
        assert_eq!(owner.library.import_progress().request_id, 0);
        let mut metadata = settings::MetadataSettings::default();
        metadata.artist.swap(0, 1);
        app.try_save_metadata(metadata, 1, 43).unwrap();
        owner.close_metadata_saves();
        assert_eq!(owner.view.metadata.saved.revision, 2);
        app.request_close();
        owner.run();
        assert!(owner.view.shutdown_error.is_none());
        let saved = settings::load_settings_owned(&sandbox.paths, &owner.installation).unwrap();
        assert_eq!(saved.audio, owner.view.audio.session.saved());
        assert_eq!(saved.metadata.revision, 2);
    }
    #[test]
    fn audio_settings_failed_stale_admission_and_close_preserve_file_and_draft() {
        let sandbox = Sandbox::new("audio-save-reject");
        let mut owner = super::super::tests::owner(&sandbox);
        let app = app(&owner);
        let mut draft = AudioSettings::default();
        draft.config.include_lfe_in_downmix = true;
        assert_eq!(
            app.try_save_audio(draft, 1, 0),
            Err(CommandAdmission::Invalid)
        );
        app.try_save_audio(draft, 9, 5).unwrap();
        owner.metadata_save_tick();
        assert!(owner.view.audio.save_message.contains("revision changed"));
        assert_eq!(owner.view.audio.session.saved().revision, 1);
        let original = br#"{"schema_version":3,"preserve":"old"}"#;
        std::fs::write(sandbox.paths.settings_path(), original).unwrap();
        app.try_save_audio(draft, 1, 6).unwrap();
        app.request_close();
        owner.run();
        assert_eq!(owner.view.audio.save_request, 6);
        assert!(!owner.view.audio.save_pending);
        assert!(owner.view.audio.save_message.contains("not saved"));
        assert!(owner.view.shutdown_error.is_some());
        assert_eq!(owner.view.audio.session.saved(), AudioSettings::default());
        assert_eq!(
            std::fs::read(sandbox.paths.settings_path()).unwrap(),
            original
        );
        assert_eq!(
            app.try_save_audio(draft, 1, 7),
            Err(CommandAdmission::Closed)
        );
    }
    #[test]
    fn audio_settings_close_consumes_admitted_save_without_normal_command_drain() {
        let sandbox = Sandbox::new("audio-save-close");
        let mut owner = super::super::tests::owner(&sandbox);
        let app = app(&owner);
        let mut draft = AudioSettings::default();
        draft.config.force_f64 = true;
        app.try_save_audio(draft, 1, 1).unwrap();
        app.request_close();
        owner.run();
        assert_eq!(owner.view.audio.session.saved().revision, 2);
        assert!(!owner.view.audio.save_pending);
        assert!(owner.view.shutdown_error.is_none());
        assert!(
            settings::load_settings_owned(&sandbox.paths, &owner.installation)
                .unwrap()
                .audio
                .config
                .force_f64
        );
    }
    #[test]
    fn audio_settings_fallback_drop_joins_and_publishes_admitted_save() {
        let sandbox = Sandbox::new("audio-save-drop");
        let owner = super::super::tests::owner(&sandbox);
        let app = app(&owner);
        let mut draft = AudioSettings::default();
        draft.config.force_f64 = true;
        app.try_save_audio(draft, 1, 51).unwrap();
        drop(owner);
        let snapshot = app.snapshot().unwrap();
        assert_eq!(snapshot.audio.save_request, 51);
        assert!(!snapshot.audio.save_pending);
        assert_eq!(snapshot.audio.session.saved().revision, 2);
        assert!(
            settings::load_settings(&sandbox.paths)
                .unwrap()
                .audio
                .config
                .force_f64
        );
    }
}
