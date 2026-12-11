//! One retained settings writer and its typed whole-document transaction.
//! Metadata presentation owns no persistence worker or recovery state.
use super::collection_router::FieldSaveSeal;
use super::*;
use crate::settings::MetadataSettings;

#[cfg(test)]
#[path = "../../dev/tests/audio_settings_uncertain.rs"]
mod audio_settings_uncertain_tests;
#[cfg(test)]
#[path = "../../dev/tests/collection_settings_writer.rs"]
mod collection_settings_writer_tests;
#[cfg(test)]
#[path = "../../dev/tests/eq_settings_writer.rs"]
mod eq_settings_writer_tests;
#[cfg(all(test, windows, not(feature = "application-queue-tests")))]
#[path = "../../dev/tests/field_settings_uncertain.rs"]
mod field_settings_uncertain_tests;
#[cfg(test)]
#[path = "../../dev/tests/metadata_save_gate.rs"]
mod metadata_save_gate_tests;
#[cfg(test)]
#[path = "../../dev/tests/settings_coordination.rs"]
mod settings_coordination_tests;
#[cfg(test)]
#[path = "../../dev/tests/settings_writer_coordination_review.rs"]
mod settings_writer_coordination_review_tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WriteOwner {
    Metadata(u64),
    Audio(u64),
    Playback(u64),
    Eq(crate::eq_contract::OperationToken),
}
impl WriteOwner {
    #[cfg(test)]
    fn id(self) -> u64 {
        match self {
            Self::Metadata(id) | Self::Audio(id) | Self::Playback(id) => id,
            Self::Eq(token) => token.get(),
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum WritePurpose {
    Replace,
    Readback,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum RecoveryPass {
    Initial,
    ReadbackRecovery,
}

/// Exactly one retained transaction. Lost acknowledgment recovery does not
/// publish uncertainty prematurely. Explicit readback of a reported uncertainty
/// keeps that state visible and retains its original complete attempt.
#[derive(Default)]
enum SaveTransaction {
    #[default]
    Idle,
    Writing(WriteOwner),
    Recovering(WriteAttempt),
    Uncertain(WriteAttempt),
    ReadingBack(WriteAttempt),
    CommittedButUnsynchronized(CommittedAudioFault),
}
struct CommittedAudioFault {
    attempt: WriteAttempt,
    receipt: AudioSaveAttempt,
    diagnostic: Arc<str>,
    shutdown_reported: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SettingsWriteBlock {
    OutcomeUncertain,
    AudioCommittedButUnsynchronized,
    FieldMirrorUnresolved,
    WriterActive,
}
impl SettingsWriteBlock {
    pub(super) fn message(self) -> &'static str {
        match self {
            Self::AudioCommittedButUnsynchronized => {
                "Audio settings were saved on disk but local synchronization failed; final replacement refused and durable candidate preserved."
            }
            Self::OutcomeUncertain => {
                "An earlier settings outcome is unresolved; final save refused and existing file preserved."
            }
            Self::FieldMirrorUnresolved => {
                "Settings SQL mirror remains unresolved; final replacement refused and existing file preserved."
            }
            Self::WriterActive => {
                "Original settings writer has not retired; final replacement refused."
            }
        }
    }
}
impl SaveTransaction {
    fn writing_owner(&self) -> Option<WriteOwner> {
        match self {
            Self::Writing(owner) => Some(*owner),
            Self::Recovering(attempt) | Self::ReadingBack(attempt) => Some(attempt.owner),
            Self::Idle | Self::Uncertain(_) | Self::CommittedButUnsynchronized(_) => None,
        }
    }
    fn uncertain(&self) -> bool {
        matches!(self, Self::Uncertain(_) | Self::ReadingBack(_))
    }
    fn pending(&self) -> bool {
        !matches!(self, Self::Idle)
    }
    fn retained_attempt(&self) -> Option<&WriteAttempt> {
        match self {
            Self::Recovering(attempt) | Self::Uncertain(attempt) | Self::ReadingBack(attempt) => {
                Some(attempt)
            }
            Self::CommittedButUnsynchronized(fault) => Some(&fault.attempt),
            _ => None,
        }
    }
}
#[derive(Default)]
pub(super) struct SettingsRuntime {
    pub(super) field_mirror: fields::Runtime,
    pub(super) writer: Option<Writer>,
    transaction: SaveTransaction,
    eq_saved: crate::eq_contract::EqDocument,
    eq_result: Option<crate::eq_contract::SaveResult>,
    playback_saved: settings::PlaybackPreferences,
    lyrics_saved: settings::LyricPreferences,
    playback_result: Option<PlaybackPreferenceSaveResult>,
}

// Transport-facing integration seam; Stage 2 does not add application commands.
#[allow(dead_code)]
pub(super) struct PlaybackPreferenceSaveResult {
    pub(super) request_id: u64,
    pub(super) candidate: settings::PlaybackPreferences,
    pub(super) outcome: settings::ConfirmedSave,
}

pub(super) enum SaveRequest {
    Fields {
        id: u64,
        seal: FieldSaveSeal,
        baseline: Box<MetadataSettings>,
        draft: Box<MetadataSettings>,
    },
    Metadata {
        id: u64,
        seal: FieldSaveSeal,
        expected: u64,
        draft: MetadataSettings,
    },
    Audio {
        id: u64,
        expected: u64,
        draft: settings::AudioSettings,
    },
}
#[derive(Default)]
pub(super) struct SaveMailbox {
    pub(super) reserved: bool,
    pub(super) pending: Option<SaveRequest>,
    pub(super) uncertain: Option<u64>,
    pub(super) readback: Option<u64>,
    pub(super) seal: Option<FieldSaveSeal>,
    pub(super) audio: Option<AudioReservation>,
    pub(super) audio_high_water: u64,
    #[cfg(test)]
    pub(super) audio_ack_fault: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AudioReservationPhase { Writing, Uncertain, CheckQueued, Checking, CommittedButUnsynchronized }
pub(super) struct AudioReservation {
    pub(super) id: u64,
    pub(super) phase: AudioReservationPhase,
    pub(super) check_epoch: u64,
}
#[derive(Default)]
enum PreviousSettings {
    #[default]
    Unknown,
    Known(Box<settings::SettingsDocumentBasis>),
}
#[derive(Clone)]
struct WriteAttempt {
    owner: WriteOwner,
    // Submission and readback retain one immutable semantic document. Cloning
    // recovery handles must not deep-clone its field registry and strings.
    settings: Arc<Settings>,
    candidate_bytes: Arc<settings::RawBytes>,
    previous: Arc<Mutex<PreviousSettings>>,
    metadata_seal: Option<FieldSaveSeal>,
}
struct WriteRequest {
    attempt: WriteAttempt,
    purpose: WritePurpose,
}
struct WriteResult {
    #[cfg(test)]
    timing: Option<(std::time::Instant, std::time::Instant)>,
    owner: WriteOwner,
    metadata_seal: Option<FieldSaveSeal>,
    metadata: MetadataSettings,
    audio: settings::AudioSettings,
    eq: crate::eq_contract::EqDocument,
    playback: settings::PlaybackPreferences,
    outcome: settings::ConfirmedSave,
}
impl WriteResult {
    fn unresolved(attempt: &WriteAttempt, error: io::Error) -> Self {
        Self {
            #[cfg(test)]
            timing: None,
            owner: attempt.owner,
            metadata_seal: attempt.metadata_seal,
            metadata: attempt.settings.metadata.clone(),
            audio: attempt.settings.audio,
            eq: attempt.settings.eq.clone(),
            playback: attempt.settings.playback,
            outcome: settings::ConfirmedSave::Uncertain(error),
        }
    }
}
// Included in the EQ root allowance; checked against the actual spawn closure.
pub(super) const EQ_WRITER_CAPTURE_ALLOWANCE: usize = 4096;
fn bounded_writer_capture<F>(capture: F) -> F {
    const { assert!(std::mem::size_of::<F>() <= EQ_WRITER_CAPTURE_ALLOWANCE) };
    capture
}

pub(super) struct Writer {
    jobs: Option<SyncSender<WriteRequest>>,
    results: mpsc::Receiver<WriteResult>,
    owner: Option<JoinHandle<()>>,
    inflight: Option<WriteAttempt>,
    recovery: RecoveryPass,
    #[cfg(test)]
    stop_before_replace: Arc<AtomicBool>,
}
const _: () = assert!(
    std::mem::size_of::<Writer>()
        + std::mem::size_of::<SettingsRuntime>()
        + 3 * std::mem::size_of::<Settings>()
        + std::mem::size_of::<WriteRequest>()
        + std::mem::size_of::<WriteResult>()
        + std::mem::size_of::<PreviousSettings>()
        < 8192
);
#[cfg(test)]
#[path = "../../dev/tests/eq_resource_writer.rs"]
mod resource_observer;
impl Writer {
    fn new(
        paths: AppPaths,
        installation: Arc<InstallationGuard>,
        application: std::sync::Weak<Shared>,
        #[cfg(test)] gate: Arc<crate::playback::device::DeviceTestGate>,
    ) -> io::Result<Self> {
        let (jobs, requests) = mpsc::sync_channel::<WriteRequest>(1);
        let (results, replies) = mpsc::sync_channel(1);
        #[cfg(test)]
        let stop_before_replace = Arc::new(AtomicBool::new(false));
        #[cfg(test)]
        let worker_stop_before_replace = stop_before_replace.clone();
        let owner = thread::Builder::new()
            .name("settings-writer".into())
            .stack_size(super::eq::I_THREAD_STACK_RESERVATION)
            .spawn(bounded_writer_capture(move || {
                while let Ok(request) = requests.recv() {
                    #[cfg(test)]
                    resource_observer::observe("before_write", &request.attempt);
                    #[cfg(test)]
                    gate.pass();
                    #[cfg(test)]
                    let began = std::time::Instant::now();
                    let attempt = request.attempt;
                    let outcome = if request.purpose == WritePurpose::Readback {
                        let mut previous = attempt.previous.lock().unwrap_or_else(|error| error.into_inner());
                        match &mut *previous {
                            PreviousSettings::Known(basis) => settings::resolve_settings_basis(
                                &paths, &installation, &attempt.settings, basis),
                            PreviousSettings::Unknown => settings::ConfirmedSave::Uncertain(io::Error::other(
                                "Settings pre-write basis was not captured; outcome unresolved")),
                        }
                    } else {
                        match settings::prepare_settings_basis(&paths, &installation, &attempt.settings, attempt.candidate_bytes.clone()) {
                            Err(error) => settings::ConfirmedSave::Rejected(error),
                            Ok(basis) => {
                                *attempt.previous.lock().unwrap_or_else(|error| error.into_inner()) = PreviousSettings::Known(Box::new(basis));
                                #[cfg(test)]
                                assert!(!worker_stop_before_replace.load(Ordering::Acquire), "Injected settings owner exit after pre-write capture and before replacement");
                                let mut previous = attempt.previous.lock().unwrap_or_else(|error| error.into_inner());
                                let PreviousSettings::Known(basis) = &mut *previous else { unreachable!() };
                                settings::save_settings_basis(&paths, &installation, &attempt.settings, basis)
                            }
                        }
                    };
                    #[cfg(test)]
                    resource_observer::observe("after_write_before_reply", &attempt);
                    if results
                        .send(WriteResult {
                            #[cfg(test)]
                            timing: Some((began, std::time::Instant::now())),
                            owner: attempt.owner,
                            metadata_seal: attempt.metadata_seal,
                            metadata: attempt.settings.metadata.clone(),
                            audio: attempt.settings.audio,
                            eq: attempt.settings.eq.clone(),
                            playback: attempt.settings.playback,
                            outcome,
                        })
                        .is_err()
                    {
                        break;
                    }
                    if let Some(application) = application.upgrade() {
                        application.signal_work();
                    }
                }
            }))?;
        Ok(Self {
            jobs: Some(jobs),
            results: replies,
            owner: Some(owner),
            inflight: None,
            recovery: RecoveryPass::Initial,
            #[cfg(test)]
            stop_before_replace,
        })
    }
    /// One active complete document. Coalescing and all four aggregate operation
    /// reservations belong to the coordinator; this writer adds no queue budget.
    fn submit(&mut self, owner: WriteOwner, settings: Settings) -> io::Result<()> {
        if self.inflight.is_some() {
            return Err(io::Error::other("Settings writer is busy"));
        }
        let settings = Arc::new(settings.normalized()?);
        let candidate_bytes = settings::serialized_settings_shared(&settings)?;
        self.submit_attempt(
            WriteAttempt {
                owner,
                settings,
                candidate_bytes,
                previous: Arc::new(Mutex::new(PreviousSettings::Unknown)),
                metadata_seal: None,
            },
            WritePurpose::Replace,
        )
    }
    fn submit_attempt(&mut self, attempt: WriteAttempt, purpose: WritePurpose) -> io::Result<()> {
        if self.inflight.is_some() {
            return Err(io::Error::other("Settings writer is busy"));
        }
        self.jobs
            .as_ref()
            .ok_or_else(|| io::Error::other("Settings writer is unavailable"))?
            .try_send(WriteRequest {
                attempt: attempt.clone(),
                purpose,
            })
            .map_err(|_| io::Error::other("Settings writer is unavailable"))?;
        self.inflight = Some(attempt);
        Ok(())
    }
    fn submit_metadata(
        &mut self,
        id: u64,
        settings: Settings,
        seal: FieldSaveSeal,
    ) -> io::Result<()> {
        if self.inflight.is_some() {
            return Err(io::Error::other("Settings writer is busy"));
        }
        let settings = Arc::new(settings.normalized()?);
        let candidate_bytes = settings::serialized_settings_shared(&settings)?;
        self.submit_attempt(
            WriteAttempt {
                owner: WriteOwner::Metadata(id),
                settings,
                candidate_bytes,
                previous: Arc::new(Mutex::new(PreviousSettings::Unknown)),
                metadata_seal: Some(seal),
            },
            WritePurpose::Replace,
        )
    }
}

#[cfg(test)]
#[test]
fn writer_normalizes_candidate_and_shares_document_with_original_attempt() {
    let sandbox = crate::test_support::Sandbox::new("writer-normalized-shared");
    let mut owner = super::tests::owner(&sandbox);
    let gate = owner.shared.metadata_write_gate.clone();
    let hold = gate.arm();
    owner.ensure_settings_writer().unwrap();
    let mut candidate = Settings::default();
    candidate.metadata.artist[0].key = "artist".into();
    candidate.metadata.artist[1].key = "TP1".into();
    let expected = candidate.metadata.normalized().unwrap();
    let writer = owner.settings_writer.writer.as_mut().unwrap();
    writer.submit(WriteOwner::Metadata(1), candidate).unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    while !gate.reached.load(Ordering::Acquire) {
        assert!(std::time::Instant::now() < deadline);
        thread::yield_now();
    }
    let original = writer.inflight.as_ref().unwrap();
    assert_eq!(original.settings.metadata, expected);
    // The actual queued worker request and retained original own the same
    // semantic allocation; repeated recovery copies retain that identity.
    assert_eq!(Arc::strong_count(&original.settings), 2);
    let recovery = original.clone();
    assert!(Arc::ptr_eq(&original.settings, &recovery.settings));
    assert!(Arc::ptr_eq(&original.candidate_bytes, &recovery.candidate_bytes));
    assert!(Arc::ptr_eq(&original.previous, &recovery.previous));
    drop(hold);
    let result = writer.results.recv_timeout(Duration::from_secs(15)).unwrap();
    assert!(matches!(result.outcome, settings::ConfirmedSave::Durable));
    assert_eq!(result.metadata, expected);
    // Drop joins this same worker after its original request is finished.
    owner.settings_writer.writer.take();
}
impl Drop for Writer {
    fn drop(&mut self) {
        self.jobs.take();
        if let Some(owner) = self.owner.take() {
            #[cfg(test)]
            let id = owner.thread().id();
            let joined = owner.join();
            #[cfg(test)]
            resource_observer::joined(id, joined.is_ok());
            let _ = joined;
        }
    }
}
impl Owner {
    /// Loaded/durably acknowledged preferences only, never an unsaved draft.
    #[allow(dead_code)]
    pub(super) fn saved_playback_preferences(&self) -> settings::PlaybackPreferences {
        self.settings_writer.playback_saved
    }
    /// One small preference document uses the existing retained writer. A caller
    /// must retain its request identity until the matching terminal result.
    #[allow(dead_code)]
    pub(super) fn start_playback_preferences_save(
        &mut self,
        request_id: u64,
        expected_revision: u64,
        draft: settings::PlaybackPreferences,
    ) -> io::Result<()> {
        if request_id == 0 {
            return Err(io::Error::other(
                "Playback settings request ID must be nonzero",
            ));
        }
        if self.field_mirror_unresolved()
            || self.settings_writer.transaction.pending()
            || self.settings_writer.eq_result.is_some()
            || self.settings_writer.playback_result.is_some()
            || self
                .shared
                .metadata_save
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .reserved
        {
            return Err(io::Error::other(
                "Settings writer is busy or has an unresolved outcome",
            ));
        }
        let previous = self.settings_writer.playback_saved;
        if previous.revision != expected_revision {
            return Err(io::Error::other(
                "Saved playback preferences changed; reload before saving",
            ));
        }
        let candidate = draft.saved_after(previous)?;
        let mut document = self.current_settings(self.view.metadata.saved.as_ref().clone());
        document.playback = candidate;
        self.ensure_settings_writer()?;
        self.settings_writer
            .writer
            .as_mut()
            .unwrap()
            .submit(WriteOwner::Playback(request_id), document)?;
        self.settings_writer.transaction =
            SaveTransaction::Writing(WriteOwner::Playback(request_id));
        Ok(())
    }
    #[allow(dead_code)]
    pub(super) fn take_playback_preferences_save_result(
        &mut self,
    ) -> Option<PlaybackPreferenceSaveResult> {
        self.settings_writer.playback_result.take()
    }
    /// Only read back the original complete candidate; never replay replacement.
    #[allow(dead_code)]
    pub(super) fn retry_uncertain_playback_preferences_readback(
        &mut self,
        request_id: u64,
    ) -> io::Result<()> {
        if self.settings_writer.transaction.writing_owner().is_some()
            || self.settings_writer.playback_result.is_some()
        {
            return Err(io::Error::other("Settings writer is busy"));
        }
        let SaveTransaction::Uncertain(attempt) = &self.settings_writer.transaction else {
            return Err(io::Error::other(
                "No unresolved playback preferences document",
            ));
        };
        if attempt.owner != WriteOwner::Playback(request_id) {
            return Err(io::Error::other(
                "Playback preferences request ID does not match",
            ));
        }
        let attempt = attempt.clone();
        self.ensure_settings_readback_writer()?;
        self.settings_writer
            .writer
            .as_mut()
            .unwrap()
            .submit_attempt(attempt.clone(), WritePurpose::Readback)?;
        self.settings_writer.transaction = SaveTransaction::ReadingBack(attempt);
        Ok(())
    }
    /// Integration must seed this with the loaded current document before any
    /// saves. The runtime's Default is for a new installation/test owner only.
    pub(super) fn initialize_eq_settings(
        &mut self,
        document: crate::eq_contract::EqDocument,
    ) -> io::Result<()> {
        document.validate()?;
        if self.settings_writer.writer.is_some()
            || self.settings_writer.transaction.pending()
            || self.settings_writer.eq_result.is_some()
        {
            return Err(io::Error::other(
                "EQ settings initialization must precede settings writes",
            ));
        }
        // The existing initialization hook owns the installation guard. Retain
        // these preferences before any complete-document writer can overwrite
        // them; no new connection, writer, or permissive legacy load is added.
        let loaded = settings::load_settings_owned(&self.paths, &self.installation)?;
        self.settings_writer.playback_saved = loaded.playback;
        self.settings_writer.lyrics_saved = loaded.lyrics;
        self.settings_writer.eq_saved = document;
        Ok(())
    }
    pub(super) fn saved_eq_settings(&self) -> &crate::eq_contract::EqDocument {
        &self.settings_writer.eq_saved
    }
    pub(super) fn settings_outcome_uncertain(&self) -> bool {
        self.settings_writer.transaction.uncertain() || self.field_mirror_unresolved()
    }
    pub(super) fn settings_write_block_reason(&self) -> Option<SettingsWriteBlock> {
        if matches!(self.settings_writer.transaction, SaveTransaction::CommittedButUnsynchronized(_)) {
            Some(SettingsWriteBlock::AudioCommittedButUnsynchronized)
        } else if self.settings_writer.transaction.uncertain() {
            Some(SettingsWriteBlock::OutcomeUncertain)
        } else if self.field_mirror_unresolved() {
            Some(SettingsWriteBlock::FieldMirrorUnresolved)
        } else if self.settings_writer.transaction.writing_owner().is_some() {
            Some(SettingsWriteBlock::WriterActive)
        } else { None }
    }
    pub(super) fn settings_writer_io_active(&self) -> bool {
        self.settings_writer.transaction.writing_owner().is_some()
            || self.settings_writer.writer.as_ref().is_some_and(|writer| writer.inflight.is_some())
    }
    pub(super) fn settings_work_pending(&self) -> bool {
        // Admission exclusion includes retained quiescent faults. Close waits
        // on writing_owner/actual mirror work, not this legacy predicate.
        self.settings_writer.transaction.pending()
            || self.settings_writer.eq_result.is_some()
            || self.settings_writer.playback_result.is_some()
    }
    /// Caller must hold its existing shared operation reservation through writer,
    /// compiler and render retirement. This method reserves no independent slot.
    /// Structural requests remain ordered at the coordinator; a full writer
    /// returns Busy so only ordinary unsent edits can be coalesced there.
    pub(super) fn start_eq_settings_save(
        &mut self,
        token: crate::eq_contract::OperationToken,
        document: crate::eq_contract::EqDocument,
    ) -> io::Result<()> {
        if self.field_mirror_unresolved()
            || self.settings_writer.transaction.pending()
            || self.settings_writer.eq_result.is_some()
            || self.settings_writer.playback_result.is_some()
        {
            return Err(io::Error::other(
                "Settings writer is busy or has an unresolved outcome",
            ));
        }
        if self
            .shared
            .metadata_save
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .reserved
        {
            return Err(io::Error::other(
                "An admitted metadata/audio save must complete first",
            ));
        }
        document.validate_successor(&self.settings_writer.eq_saved)?;
        let mut settings = self.current_settings(self.view.metadata.saved.as_ref().clone());
        settings.eq = document;
        self.ensure_settings_writer()?;
        self.settings_writer
            .writer
            .as_mut()
            .unwrap()
            .submit(WriteOwner::Eq(token), settings)?;
        self.settings_writer.transaction = SaveTransaction::Writing(WriteOwner::Eq(token));
        Ok(())
    }
    pub(super) fn take_eq_settings_save_result(
        &mut self,
    ) -> Option<crate::eq_contract::SaveResult> {
        self.settings_writer.eq_result.take()
    }
    /// Explicit recovery retries readback of the same complete document only.
    /// It must retain the original coordinator operation reservation/token.
    pub(super) fn retry_uncertain_eq_readback(&mut self) -> io::Result<()> {
        if self.settings_writer.transaction.writing_owner().is_some()
            || self.settings_writer.eq_result.is_some()
        {
            return Err(io::Error::other("Settings writer is busy"));
        }
        let SaveTransaction::Uncertain(attempt) = &self.settings_writer.transaction else {
            return Err(io::Error::other("No unresolved EQ settings document"));
        };
        if !matches!(attempt.owner, WriteOwner::Eq(_)) {
            return Err(io::Error::other("No unresolved EQ settings document"));
        }
        let attempt = attempt.clone();
        self.ensure_settings_readback_writer()?;
        self.settings_writer
            .writer
            .as_mut()
            .unwrap()
            .submit_attempt(attempt.clone(), WritePurpose::Readback)?;
        self.settings_writer.transaction = SaveTransaction::ReadingBack(attempt);
        Ok(())
    }
    fn ensure_settings_writer(&mut self) -> io::Result<()> {
        if self.settings_writer.writer.is_none() {
            self.settings_writer.writer = Some(Writer::new(
                self.paths.clone(),
                self.installation.clone(),
                Arc::downgrade(&self.shared),
                #[cfg(test)]
                self.shared.metadata_write_gate.clone(),
            )?);
        }
        Ok(())
    }
    fn ensure_settings_readback_writer(&mut self) -> io::Result<()> {
        // A failed recovery owner may have reported uncertainty through its
        // disconnected result channel. Join it before a read-only successor;
        // retain a healthy worker and the original complete attempt unchanged.
        if self.settings_writer.writer.as_ref().is_some_and(|writer| {
            writer.owner.as_ref().is_none_or(JoinHandle::is_finished)
        }) {
            self.settings_writer.writer.take();
        }
        self.ensure_settings_writer()
    }
    pub(super) fn current_settings(&self, metadata: MetadataSettings) -> Settings {
        let (window, columns) = self
            .shared
            .presentation
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .unwrap_or((self.view.window_geometry, self.view.columns));
        Settings {
            metadata,
            lyrics: self
                .shared
                .lyric_preferences
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .unwrap_or(self.settings_writer.lyrics_saved),
            eq: self.settings_writer.eq_saved.clone(),
            playback: self.settings_writer.playback_saved,
            audio: self.view.audio.session.saved(),
            window,
            columns,
            presentation: self
                .shared
                .presentation_preferences
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .unwrap_or(self.view.presentation),
            motion_speed: self
                .shared
                .presentation_speed
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .unwrap_or(self.view.motion_speed),
            volume_percent: (self.view.gain * 100.0).round() as u8,
            schema_version: settings::SETTINGS_SCHEMA_VERSION,
        }
    }
    fn finish_metadata_save(
        &mut self,
        id: u64,
        seal: Option<FieldSaveSeal>,
        result: io::Result<MetadataSettings>,
    ) {
        if matches!(self.settings_writer.transaction, SaveTransaction::CommittedButUnsynchronized(_)) {
            return;
        }
        let mut slot = self
            .shared
            .metadata_save
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let Some(seal) = seal.filter(|s| s.matches_request(id) && slot.seal == Some(*s)) else {
            return;
        };
        let mut mailbox = self
            .shared
            .collections
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if !mailbox.finish_field_save(seal) {
            return;
        }
        slot.seal = None;
        slot.reserved = false;
        slot.uncertain = None;
        slot.readback = None;
        drop(mailbox);
        drop(slot);
        self.view.metadata.save_request = id;
        self.view.metadata.save_pending = false;
        self.view.metadata.save_uncertain = false;
        self.view.metadata.save_readback_pending = false;
        self.view.metadata.save_durable = result.is_ok();
        match result {
            Ok(saved) => {
                self.view.metadata.save_message = format!(
                    "Saved library fields, extraction revision {}. Existing tracks were not reread.",
                    saved.revision
                )
                .into();
                self.view.metadata.saved = Arc::new(saved);
            }
            Err(error) => {
                self.view.metadata.save_message = bounded_error(&format!(
                    "Metadata settings were not saved: {error}. The previous saved mapping remains active."
                ));
                if self.shared.closing.load(Ordering::Acquire) {
                    self.fail_shutdown("Metadata settings save", &error.to_string());
                }
            }
        }
        self.field_save_finished();
    }
    fn metadata_save_uncertain(&mut self, id: u64, seal: Option<FieldSaveSeal>, error: io::Error) {
        let mut slot = self
            .shared
            .metadata_save
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if !seal.is_some_and(|s| s.matches_request(id) && slot.seal == Some(s)) {
            return;
        }
        slot.reserved = true;
        slot.uncertain = Some(id);
        drop(slot);
        self.view.metadata.save_request = id;
        self.view.metadata.save_pending = true;
        self.view.metadata.save_uncertain = true;
        self.view.metadata.save_readback_pending = false;
        self.view.metadata.save_durable = false;
        self.view.metadata.save_message = bounded_error(&format!(
            "Field save outcome is unresolved: {error}. Original edit retained. Check saved outcome to reread only; further saves are blocked."
        ));
    }
    fn metadata_readback(&mut self, id: u64) {
        let SaveTransaction::Uncertain(attempt) = &self.settings_writer.transaction else {
            return;
        };
        if attempt.owner != WriteOwner::Metadata(id) {
            return;
        }
        let attempt = attempt.clone();
        let result = self.ensure_settings_readback_writer().and_then(|()| {
            self.settings_writer
                .writer
                .as_mut()
                .unwrap()
                .submit_attempt(attempt.clone(), WritePurpose::Readback)
        });
        match result {
            Ok(()) => {
                self.settings_writer.transaction = SaveTransaction::ReadingBack(attempt);
                self.view.metadata.save_readback_pending = true;
                self.view.metadata.save_message =
                    "Checking the original field save outcome; no replacement will be attempted…"
                        .into();
            }
            Err(error) => self.metadata_save_uncertain(id, attempt.metadata_seal, error),
        }
    }
    fn audio_state(&mut self, state: AudioSaveState, message: Arc<str>) {
        self.view.audio.save_state = state;
        self.view.audio.save_pending = state.storage_unresolved();
        self.view.audio.save_message = message;
    }
    fn finish_audio_save(
        &mut self,
        id: u64,
        outcome: settings::ConfirmedSave,
        audio: settings::AudioSettings,
        attempt: Option<WriteAttempt>,
    ) {
        let mut slot = self
            .shared
            .metadata_save
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let Some(reservation) = slot
            .audio
            .as_mut()
            .filter(|a| a.id == id && a.phase != AudioReservationPhase::CommittedButUnsynchronized)
        else {
            return;
        };
        self.view.audio.check_epoch = reservation.check_epoch;
        match outcome {
            settings::ConfirmedSave::Uncertain(error) => {
                reservation.phase = AudioReservationPhase::Uncertain;
                drop(slot);
                self.settings_writer.transaction = SaveTransaction::Uncertain(attempt.expect("Uncertain Audio retains original complete attempt"));
                self.audio_state(AudioSaveState::Uncertain, bounded_error(&format!(
                    "Audio save outcome is unresolved: {error}. Your submitted preferences are retained. Check saved outcome rereads the original attempt without saving again. Further settings saves are blocked.")));
            }
            settings::ConfirmedSave::Durable => {
                let receipt = self.view.audio.save_attempt.expect("Admitted Audio retains its receipt");
                let acknowledged = (|| -> io::Result<()> {
                    if receipt.request_id != id || receipt.candidate != audio
                        || receipt.baseline != self.view.audio.session.saved() {
                        return Err(io::Error::other("Original audio acknowledgment baseline changed"));
                    }
                    #[cfg(test)]
                    if std::mem::take(&mut slot.audio_ack_fault) {
                        return Err(io::Error::other("Injected post-Durable audio acknowledgment failure"));
                    }
                    self.view.audio.session.acknowledge_saved(audio)
                })();
                match acknowledged {
                    Ok(()) => {
                        slot.audio = None;
                        slot.reserved = false;
                        drop(slot);
                        self.settings_writer.transaction = SaveTransaction::Idle;
                        self.audio_state(AudioSaveState::Committed, format!(
                            "Saved audio revision {}. Applies on the next explicit Play or Resume.", audio.revision).into());
                    }
                    Err(error) => {
                        slot.audio.as_mut().unwrap().phase = AudioReservationPhase::CommittedButUnsynchronized;
                        drop(slot);
                        let diagnostic = bounded_error(&error.to_string());
                        self.settings_writer.transaction = SaveTransaction::CommittedButUnsynchronized(CommittedAudioFault {
                            attempt: attempt.expect("Durable Audio retains original complete attempt"), receipt,
                            diagnostic: diagnostic.clone(), shutdown_reported: false,
                        });
                        self.audio_state(AudioSaveState::CommittedButUnsynchronized, bounded_error(&format!(
                            "Audio settings were saved on disk, but local synchronization failed: {diagnostic}. The current session and last confirmed local preferences are unchanged. Further settings saves are blocked. Close and restart to reload saved settings.")));
                    }
                }
            }
            settings::ConfirmedSave::Rejected(error) => {
                slot.audio = None;
                slot.reserved = false;
                drop(slot);
                // A rejected queued request must not release another retained owner.
                if !self.settings_writer.transaction.uncertain() || attempt.is_some() {
                    self.settings_writer.transaction = SaveTransaction::Idle;
                }
                self.audio_state(AudioSaveState::Failed, bounded_error(&format!(
                    "Audio settings were not saved: {error}. The previous saved preferences remain.")));
                if self.shared.closing.load(Ordering::Acquire) {
                    self.fail_shutdown("Audio settings save", &error.to_string());
                }
            }
        }
    }
    fn audio_readback(&mut self, id: u64, epoch: u64) {
        let SaveTransaction::Uncertain(attempt) = &self.settings_writer.transaction else {
            return;
        };
        if attempt.owner != WriteOwner::Audio(id) {
            return;
        }
        let attempt = attempt.clone();
        {
            let mut slot = self
                .shared
                .metadata_save
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let Some(reservation) = slot.audio.as_mut().filter(|a| {
                a.id == id
                    && a.check_epoch == epoch
                    && a.phase == AudioReservationPhase::CheckQueued
            }) else {
                return;
            };
            reservation.phase = AudioReservationPhase::Checking;
        }
        self.view.audio.check_epoch = epoch;
        let result = self.ensure_settings_readback_writer().and_then(|()| {
            self.settings_writer
                .writer
                .as_mut()
                .unwrap()
                .submit_attempt(attempt.clone(), WritePurpose::Readback)
        });
        match result {
            Ok(()) => {
                self.settings_writer.transaction = SaveTransaction::ReadingBack(attempt);
                self.audio_state(AudioSaveState::Checking, "Checking the original audio save outcome; no replacement will be attempted…".into());
            }
            Err(error) => self.finish_audio_save(id, settings::ConfirmedSave::Uncertain(error), attempt.settings.audio, Some(attempt)),
        }
    }
    pub(super) fn metadata_save_tick(&mut self) {
        self.fields_tick();
        let mut completed = None;
        let mut recover = None;
        if let Some(writer) = &self.settings_writer.writer {
            match writer.results.try_recv() {
                Ok(reply)
                    if self.settings_writer.transaction.writing_owner() == Some(reply.owner)
                        && match reply.owner {
                            WriteOwner::Metadata(id) => {
                                writer
                                    .inflight
                                    .as_ref()
                                    .is_some_and(|a| a.metadata_seal == reply.metadata_seal)
                                    && self
                                        .shared
                                        .metadata_save
                                        .lock()
                                        .unwrap_or_else(|e| e.into_inner())
                                        .seal
                                        .is_some_and(|s| {
                                            s.matches_request(id) && Some(s) == reply.metadata_seal
                                        })
                            }
                            WriteOwner::Audio(id) => {
                                self.shared
                                    .metadata_save
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .audio
                                    .as_ref()
                                    .is_some_and(|a| {
                                        a.id == id
                                            && matches!(
                                                a.phase,
                                                AudioReservationPhase::Writing
                                                    | AudioReservationPhase::Checking
                                            )
                                    })
                                    && writer.inflight.as_ref().is_some_and(|a| {
                                        a.owner == reply.owner && a.settings.audio == reply.audio
                                    })
                                    && self.view.audio.save_attempt.is_some_and(|a| {
                                        a.request_id == id && a.candidate == reply.audio
                                    })
                            }
                            _ => true,
                        } =>
                {
                    completed = Some(reply);
                }
                Err(mpsc::TryRecvError::Disconnected)
                    if self.settings_writer.transaction.writing_owner().is_some() =>
                {
                    if writer.recovery == RecoveryPass::Initial {
                        recover = writer.inflight.clone();
                    } else {
                        completed = Some(WriteResult::unresolved(
                            writer.inflight.as_ref().unwrap(),
                            io::Error::other(
                                "Settings readback owner stopped before acknowledgment",
                            ),
                        ));
                    }
                }
                _ => {}
            }
        }
        if let Some(attempt) = recover {
            // Join the stopped owner before starting its one readback successor.
            // A lost reply never repeats replacement or loses the original basis.
            self.settings_writer.transaction = if self.settings_writer.transaction.uncertain() {
                SaveTransaction::ReadingBack(attempt.clone())
            } else {
                SaveTransaction::Recovering(attempt.clone())
            };
            self.settings_writer.writer.take();
            let recovery = self.ensure_settings_writer().and_then(|()| {
                let writer = self.settings_writer.writer.as_mut().unwrap();
                writer.recovery = RecoveryPass::ReadbackRecovery;
                writer.submit_attempt(attempt.clone(), WritePurpose::Readback)
            });
            if let Err(error) = recovery {
                completed = Some(WriteResult::unresolved(&attempt, error));
            }
        }
        if let Some(reply) = completed {
            #[cfg(test)]
            if let WriteOwner::Eq(token) = reply.owner
                && let Some((begin, end)) = reply.timing
            {
                self.eq_timing_at("writer_begin", token, begin);
                self.eq_timing_at("writer_end", token, end);
                self.eq_timing_at("writer_taken", token, std::time::Instant::now());
            }
            let candidate = self.settings_writer.writer.as_mut().and_then(|writer| {
                writer.recovery = RecoveryPass::Initial;
                writer.inflight.take()
            }).or_else(|| self.settings_writer.transaction.retained_attempt().cloned());
            let mut durable_document = matches!(reply.outcome, settings::ConfirmedSave::Durable)
                .then(|| candidate.as_ref().map(|a| a.settings.clone())).flatten();
            if !matches!(reply.owner, WriteOwner::Audio(_)) {
                if let Some(document) = durable_document.take() {
                    self.fields_saved(Arc::unwrap_or_clone(document));
                }
                self.settings_writer.transaction =
                if matches!(reply.outcome, settings::ConfirmedSave::Uncertain(_)) {
                    SaveTransaction::Uncertain(
                        candidate.clone()
                            .expect(
                                "An unresolved settings transaction retains its complete attempt",
                            ),
                    )
                } else {
                    SaveTransaction::Idle
                };
            }
            match reply.owner {
                WriteOwner::Playback(request_id) => {
                    if matches!(reply.outcome, settings::ConfirmedSave::Durable) {
                        self.settings_writer.playback_saved = reply.playback;
                    }
                    self.settings_writer.playback_result = Some(PlaybackPreferenceSaveResult {
                        request_id,
                        candidate: reply.playback,
                        outcome: reply.outcome,
                    });
                }
                WriteOwner::Eq(token) => {
                    use crate::eq_contract::{SaveDisposition, SaveFailure, SaveResult};
                    let document = reply.eq;
                    let disposition = match reply.outcome {
                        settings::ConfirmedSave::Durable => {
                            self.settings_writer.eq_saved = document.clone();
                            SaveDisposition::Durable
                        }
                        settings::ConfirmedSave::Rejected(_error) => {
                            #[cfg(test)]
                            {
                                self.shared.eq.lock().unwrap_or_else(|error| error.into_inner())
                                    .settings_os_rejection = _error.raw_os_error().map(|code| (token, code));
                            }
                            SaveDisposition::Rejected(SaveFailure::Storage)
                        }
                        settings::ConfirmedSave::Uncertain(_) => SaveDisposition::Uncertain,
                    };
                    self.settings_writer.eq_result = Some(SaveResult {
                        token,
                        document_revision: document.revision,
                        disposition,
                    });
                }
                WriteOwner::Metadata(id) => match reply.outcome {
                    settings::ConfirmedSave::Durable => {
                        self.finish_metadata_save(id, reply.metadata_seal, Ok(reply.metadata))
                    }
                    settings::ConfirmedSave::Rejected(error) => {
                        self.finish_metadata_save(id, reply.metadata_seal, Err(error))
                    }
                    settings::ConfirmedSave::Uncertain(error) => {
                        self.metadata_save_uncertain(id, reply.metadata_seal, error)
                    }
                },
                WriteOwner::Audio(id) => {
                    self.finish_audio_save(id, reply.outcome, reply.audio, candidate);
                }
            }
            if let Some(document) = durable_document {
                // SQL mirroring cannot clear a retained Audio synchronization
                // fault; storage durability and local acknowledgment are separate.
                self.fields_saved(Arc::unwrap_or_clone(document));
            }
        }
        if self.settings_writer.transaction.writing_owner().is_some() {
            return;
        }
        if matches!(self.settings_writer.transaction, SaveTransaction::CommittedButUnsynchronized(_)) {
            return;
        }
        let audio_check = {
            let slot = self.shared.metadata_save.lock().unwrap_or_else(|e| e.into_inner());
            slot.audio.as_ref().filter(|a| a.phase == AudioReservationPhase::CheckQueued)
                .map(|a| (a.id, a.check_epoch))
        };
        if let Some((id, epoch)) = audio_check {
            self.audio_readback(id, epoch);
            return;
        }
        let readback = self
            .shared
            .metadata_save
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .readback
            .take();
        if let Some(id) = readback {
            self.metadata_readback(id);
            return;
        }
        let request = self
            .shared
            .metadata_save
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pending
            .take();
        let Some(request) = request else {
            return;
        };
        // A known durable document still owns the installation while its SQL
        // mirror outcome is unresolved. Retire this admitted request with its
        // original acknowledgment rather than replacing that document again.
        if self.settings_writer.transaction.uncertain() || self.field_mirror_unresolved() {
            let error = io::Error::other(if self.field_mirror_unresolved() {
                "Settings SQL mirror remains unresolved; existing file preserved and further saves refused"
            } else {
                "Settings outcome is unresolved; existing file preserved and further saves refused"
            });
            match request {
                SaveRequest::Audio { id, expected, draft } => {
                    self.prepare_audio_receipt(id, expected, draft);
                    self.finish_audio_save(id, settings::ConfirmedSave::Rejected(error), draft, None);
                }
                SaveRequest::Metadata { id, seal, .. } | SaveRequest::Fields { id, seal, .. } => {
                    self.finish_metadata_save(id, Some(seal), Err(error))
                }
            }
            return;
        }
        match request {
            SaveRequest::Fields {
                id,
                seal,
                baseline,
                draft,
            } => {
                if baseline.as_ref() != self.view.metadata.saved.as_ref() {
                    self.finish_metadata_save(
                        id,
                        Some(seal),
                        Err(io::Error::other(
                            "Saved field document changed; rebase the edit before saving",
                        )),
                    );
                } else {
                    self.start_metadata_save(id, baseline.revision, *draft, seal);
                }
            }
            SaveRequest::Audio {
                id,
                expected,
                draft,
            } => self.start_audio_save(id, expected, draft),
            SaveRequest::Metadata {
                id,
                seal,
                expected,
                draft,
            } => match draft.rebase_artist_edit(&self.view.metadata.saved) {
                Ok(draft) => self.start_metadata_save(id, expected, draft, seal),
                Err(error) => self.finish_metadata_save(id, Some(seal), Err(error)),
            },
        }
    }
    fn start_metadata_save(
        &mut self,
        id: u64,
        expected: u64,
        draft: MetadataSettings,
        seal: FieldSaveSeal,
    ) {
        self.view.metadata.save_request = id;
        self.view.metadata.save_pending = true;
        self.view.metadata.save_message =
            "Saving artist fields; waiting for durable storage acknowledgment…".into();
        let metadata = if expected == self.view.metadata.saved.revision {
            draft.saved_after(&self.view.metadata.saved)
        } else {
            Err(io::Error::other(
                "Saved mapping changed; reload the saved fields before saving again",
            ))
        };
        let result = (|| -> io::Result<()> {
            let metadata = metadata?;
            self.ensure_settings_writer()?;
            let settings = self.current_settings(metadata);
            self.settings_writer
                .writer
                .as_mut()
                .unwrap()
                .submit_metadata(id, settings, seal)?;
            self.settings_writer.transaction = SaveTransaction::Writing(WriteOwner::Metadata(id));
            Ok(())
        })();
        if let Err(error) = result {
            self.finish_metadata_save(id, Some(seal), Err(error));
        }
    }
    fn prepare_audio_receipt(&mut self, id: u64, expected: u64, draft: settings::AudioSettings) {
        self.view.audio.save_request = id;
        self.view.audio.check_epoch = 0;
        let baseline = self.view.audio.session.saved();
        self.view.audio.save_attempt = Some(AudioSaveAttempt {
            request_id: id, expected_revision: expected, baseline,
            candidate: draft.saved_after(baseline).unwrap_or(draft),
        });
    }
    fn start_audio_save(&mut self, id: u64, expected: u64, draft: settings::AudioSettings) {
        if !self.shared.metadata_save.lock().unwrap_or_else(|e| e.into_inner())
            .audio.as_ref().is_some_and(|a| a.id == id && a.phase == AudioReservationPhase::Writing) { return; }
        self.prepare_audio_receipt(id, expected, draft);
        self.audio_state(AudioSaveState::Pending,
            "Saving audio preferences; waiting for durable storage acknowledgment…".into());
        let result = (|| -> io::Result<()> {
            let previous = self.view.audio.session.saved();
            if expected != previous.revision {
                return Err(io::Error::other(
                    "Saved audio revision changed; reload before saving again",
                ));
            }
            let audio = draft.saved_after(previous)?;
            self.ensure_settings_writer()?;
            let mut settings = self.current_settings(self.view.metadata.saved.as_ref().clone());
            settings.audio = audio;
            self.settings_writer
                .writer
                .as_mut()
                .unwrap()
                .submit(WriteOwner::Audio(id), settings)?;
            self.settings_writer.transaction = SaveTransaction::Writing(WriteOwner::Audio(id));
            Ok(())
        })();
        if let Err(error) = result {
            self.finish_audio_save(id, settings::ConfirmedSave::Rejected(error), draft, None);
        }
    }
    pub(super) fn close_metadata_saves(&mut self) {
        // The close fence and save admission share the slot lock/closing flag.
        // Consume an admitted slot even when normal command draining stopped.
        self.metadata_save_tick();
        while self.settings_writer.transaction.writing_owner().is_some() || self.fields_pending() {
            self.metadata_save_tick();
            self.publish();
            let queue = self
                .shared
                .commands
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            drop(
                self.shared
                    .wake
                    .wait_timeout(queue, Duration::from_millis(20))
                    .unwrap_or_else(|e| e.into_inner()),
            );
        }
        if let Some(mut writer) = self.settings_writer.writer.take() {
            writer.jobs.take();
            let failed = writer.owner.take().is_some_and(|owner| {
                #[cfg(test)]
                let id = owner.thread().id();
                let result = owner.join();
                #[cfg(test)]
                resource_observer::joined(id, result.is_ok());
                result.is_err()
            });
            if failed {
                self.fail_shutdown("Settings writer", "Worker panicked during close.");
            }
        }
        let diagnostic = if let SaveTransaction::CommittedButUnsynchronized(fault) = &mut self.settings_writer.transaction {
            if !fault.shutdown_reported {
                fault.shutdown_reported = true;
                Some(format!(
                    "Saved revision {}: {}",
                    fault.receipt.candidate.revision, fault.diagnostic
                ))
            } else { None }
        } else { None };
        if let Some(diagnostic) = diagnostic {
            self.fail_shutdown("Audio settings saved on disk; local synchronization failed", &diagnostic);
        }
    }
}
