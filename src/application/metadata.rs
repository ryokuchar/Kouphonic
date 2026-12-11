//! Durable mapping acknowledgments and selected metadata use independent mailboxes.
use super::*;
use crate::metadata::text::FieldId;
use crate::settings::MetadataSettings;
use crate::worker::{AttemptStatus, DetailsResponse, MetadataDetails, MetadataDetailsResult};

use super::settings_writer::SaveRequest;

#[cfg(test)]
#[path = "../../dev/tests/application_metadata_async.rs"]
mod async_state_tests;

#[derive(Clone, Debug)]
pub struct MetadataPresentation {
    pub saved: Arc<MetadataSettings>,
    pub save_request: u64,
    pub save_pending: bool,
    /// The original complete attempt is unresolved; no replacement is allowed.
    pub save_uncertain: bool,
    pub save_readback_pending: bool,
    /// Meaningful only for this matching, nonpending request's terminal ACK.
    pub save_durable: bool,
    pub save_message: Arc<str>,
    pub refresh: ImportProgress,
    pub refresh_message: Arc<str>,
    pub cancel_requested: Option<u64>,
    pub details: Option<Arc<MetadataDetails>>,
    pub information: Option<Arc<crate::library_fields::information::Information>>,
    pub information_message:Arc<str>,
    pub captured: Option<Arc<crate::metadata::artwork::DisplayTarget>>,
    pub capture_reply:Option<(Arc<crate::metadata::artwork::DisplayTarget>,bool)>,
    pub details_request: u64,
    pub details_pending: bool,
    pub details_message: Arc<str>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::Sandbox;
    use std::time::Instant;
    #[track_caller]
    fn wait(mut predicate: impl FnMut() -> bool) {
        let start = Instant::now();
        while !predicate() {
            assert!(start.elapsed() < Duration::from_secs(15));
            thread::yield_now();
        }
    }
    fn changed() -> MetadataSettings {
        let mut settings = MetadataSettings::default();
        settings.artist.swap(0, 1);
        settings
    }
    #[test]
    fn interaction_mirror_save_admission_keeps_intent_proof_and_original_insert() {
        let sandbox = Sandbox::new("interaction-save-document-proof");
        let mut owner = super::super::tests::owner(&sandbox);
        let application = app(&owner);
        wait(|| {
            owner.metadata_save_tick();
            owner.view.fields.actions_current()
        });
        let original = owner.view.fields.action_proof().unwrap();
        let baseline = owner.view.metadata.saved.registry().unwrap();
        let mut draft = baseline.clone();
        draft.fields[1].width += 1;
        assert_eq!(
            application.try_save_fields(draft.clone(), baseline.clone(), 1801),
            Err(CommandAdmission::Superseded)
        );
        {
            let _mailbox = owner.shared.collections.lock().unwrap();
            assert_eq!(
                application.try_save_fields_with_proof(
                    draft.clone(),
                    baseline.clone(),
                    1801,
                    original
                ),
                Err(CommandAdmission::Busy)
            );
            assert!(!owner.shared.metadata_save.lock().unwrap().reserved);
        }
        // A compatible complete document save closes action currency while
        // retaining semantic field presentation and registry identity.
        let mut saved = settings::load_settings_owned(&owner.paths, &owner.installation).unwrap();
        saved.volume_percent = 61;
        settings::save_settings_owned(&owner.paths, &saved, &owner.installation).unwrap();
        owner.fields_saved(saved);
        assert!(owner.view.fields.semantic_ready());
        assert_eq!(
            application.try_save_fields_with_proof(draft.clone(), baseline.clone(), 1801, original),
            Err(CommandAdmission::Superseded)
        );
        wait(|| {
            owner.metadata_save_tick();
            owner.view.fields.actions_current()
        });
        let latest = owner.view.fields.action_proof().unwrap();
        assert_ne!(original, latest);
        assert_eq!(
            application.try_save_fields_with_proof(draft.clone(), baseline.clone(), 1801, original),
            Err(CommandAdmission::Superseded)
        );
        application
            .try_save_fields_with_proof(draft, baseline, 1801, latest)
            .unwrap();
        // Currency closes after slot insertion. This admitted request remains
        // original work and must produce its matching durable result.
        let mut saved = settings::load_settings_owned(&owner.paths, &owner.installation).unwrap();
        saved.volume_percent = 62;
        settings::save_settings_owned(&owner.paths, &saved, &owner.installation).unwrap();
        owner.fields_saved(saved);
        wait(|| {
            owner.metadata_save_tick();
            owner.view.metadata.save_request == 1801 && !owner.view.metadata.save_pending
        });
        assert!(owner.view.metadata.save_durable);
        application.request_close();
        owner.run();
        assert!(owner.view.shutdown_error.is_none());
    }
    fn app(owner: &Owner) -> Application {
        Application {
            shared: owner.shared.clone(),
            owner: std::sync::Mutex::new((None, false)),
        }
    }
    #[test]
    fn field_foundation_application_registry_save_rejects_exact_baseline_drift() {
        let sandbox = Sandbox::new("field-save-baseline");
        let mut owner = super::super::tests::owner(&sandbox);
        let application = app(&owner);
        wait(|| {
            owner.metadata_save_tick();
            owner.view.fields.actions_current()
        });
        let document = owner.view.fields.action_proof().unwrap();
        let baseline = owner.view.metadata.saved.registry().unwrap();
        let mut first = baseline.clone();
        first.fields[1].songs = false;
        application
            .try_save_fields_with_proof(first, baseline.clone(), 801, document)
            .unwrap();
        wait(|| {
            owner.metadata_save_tick();
            owner.view.metadata.save_request == 801
                && !owner.view.metadata.save_pending
                && owner.view.fields.actions_current()
        });
        assert_eq!(
            owner
                .view
                .metadata
                .saved
                .registry()
                .unwrap()
                .extraction_revision,
            1
        );
        assert_eq!(
            owner
                .view
                .metadata
                .saved
                .registry()
                .unwrap()
                .presentation_revision,
            2
        );
        let mut stale = baseline.clone();
        stale.fields[2].name = "Stale edit".into();
        let document = owner.view.fields.action_proof().unwrap();
        application
            .try_save_fields_with_proof(stale, baseline, 802, document)
            .unwrap();
        owner.metadata_save_tick();
        assert!(
            owner
                .view
                .metadata
                .save_message
                .contains("Saved field document changed")
        );
        assert_eq!(
            owner.view.metadata.saved.registry().unwrap().fields[2].name,
            "Album"
        );
        application.request_close();
        owner.run();
        assert!(owner.view.shutdown_error.is_none());
    }
    #[test]
    fn metadata_page_reset_requires_matching_displayed_request() {
        let sandbox = Sandbox::new("metadata-page-reset-identity");
        let mut owner = super::super::tests::owner(&sandbox);
        owner.metadata.visible = true;
        owner.view.metadata.details_request = 12;
        owner.metadata.wanted = Some((37, Some(9)));
        owner.metadata_page(false, 11);
        assert_eq!(owner.metadata.wanted, Some((37, Some(9))));
        owner.metadata_page(false, 12);
        assert_eq!(owner.metadata.wanted, Some((0, None)));
        app(&owner).request_close();
        owner.run();
        assert!(owner.view.shutdown_error.is_none());
    }
    #[test]
    fn metadata_settings_application_durable_ack_transport_and_final_mailboxes() {
        let sandbox = Sandbox::new("metadata-save-ack");
        let mut owner = super::super::tests::owner(&sandbox);
        let app = app(&owner);
        let gate = owner.shared.metadata_write_gate.clone();
        let hold = gate.arm();
        app.try_save_metadata(changed(), 1, 101).unwrap();
        owner.metadata_save_tick();
        wait(|| gate.reached.load(Ordering::Acquire));
        assert!(owner.view.metadata.save_pending);
        assert_eq!(owner.view.metadata.saved.revision, 1);
        assert_eq!(
            app.try_save_metadata(changed(), 1, 102),
            Err(CommandAdmission::Full)
        );
        let revision = owner.library.database_generation();
        owner.command(Command::Gain(0.37));
        owner.command(Command::Stop);
        owner.command(Command::Query(
            Query::new("still responsive", Direction::Ascending).unwrap(),
        ));
        assert_eq!(owner.view.gain, 0.37);
        assert_eq!(owner.library.database_generation(), revision);
        assert_eq!(owner.library.import_progress().request_id, 0);
        let mut preferences = settings::PresentationSettings::default();
        preferences.fonts.regular = 40;
        preferences.sidebar_expanded = true;
        preferences.workspace.set_ratio(0, 0.7);
        app.set_presentation_preferences(preferences);
        app.set_motion_speed(settings::MotionSpeed::Fast);
        let window = settings::WindowGeometry {
            width: 1234,
            height: 789,
            maximized: false,
        };
        app.set_presentation(window, [200, 150, 130, 90]);
        drop(hold);
        app.request_close();
        owner.run();
        assert_eq!(owner.view.metadata.saved.revision, 2);
        assert!(owner.view.shutdown_error.is_none());
        let saved = settings::load_settings_owned(&sandbox.paths, &owner.installation).unwrap();
        assert_eq!(
            saved.metadata,
            changed().saved_after(&MetadataSettings::default()).unwrap()
        );
        assert_eq!(saved.presentation, preferences);
        assert_eq!(saved.volume_percent, 37);
        assert_eq!(saved.window, window);
        assert_eq!(saved.columns, [200, 150, 130, 90]);
        assert_eq!(saved.motion_speed, settings::MotionSpeed::Fast);
    }
    #[test]
    fn metadata_settings_close_consumes_admitted_save_before_normal_drain() {
        let sandbox = Sandbox::new("metadata-close-slot");
        let mut owner = super::super::tests::owner(&sandbox);
        let app = app(&owner);
        app.try_save_metadata(changed(), 1, 1).unwrap();
        app.request_close();
        assert_eq!(
            app.try_save_metadata(changed(), 1, 2),
            Err(CommandAdmission::Closed)
        );
        owner.run();
        assert_eq!(owner.view.metadata.saved.revision, 2);
        assert_eq!(owner.view.metadata.save_request, 1);
        assert!(!owner.view.metadata.save_pending);
        assert_eq!(
            settings::load_settings_owned(&sandbox.paths, &owner.installation)
                .unwrap()
                .metadata
                .revision,
            2
        );
    }
    #[test]
    fn metadata_settings_fallback_drop_publishes_admitted_durable_mapping() {
        let sandbox = Sandbox::new("metadata-drop-slot");
        let owner = super::super::tests::owner(&sandbox);
        let app = app(&owner);
        app.try_save_metadata(changed(), 1, 50).unwrap();
        drop(owner);
        let snapshot = app.snapshot().unwrap();
        assert_eq!(snapshot.metadata.saved.revision, 2);
        assert_eq!(snapshot.metadata.save_request, 50);
        assert!(!snapshot.metadata.save_pending);
        assert_eq!(
            settings::load_settings(&sandbox.paths)
                .unwrap()
                .metadata
                .revision,
            2
        );
    }
    #[test]
    fn metadata_settings_failed_save_preserves_original_and_never_replays_draft_on_close() {
        let sandbox = Sandbox::new("metadata-save-denied");
        let mut owner = super::super::tests::owner(&sandbox);
        let app = app(&owner);
        let original = br#"{"schema_version":2,"preserve":"incompatible"}"#;
        std::fs::write(sandbox.paths.settings_path(), original).unwrap();
        app.try_save_metadata(changed(), 1, 1).unwrap();
        owner.metadata_save_tick();
        wait(|| {
            owner.metadata_save_tick();
            !owner.view.metadata.save_pending
        });
        assert_eq!(owner.view.metadata.saved.revision, 1);
        assert!(owner.view.metadata.save_message.contains("not saved"));
        app.request_close();
        owner.run();
        assert!(owner.view.shutdown_error.is_some());
        assert_eq!(
            std::fs::read(sandbox.paths.settings_path()).unwrap(),
            original
        );
    }
    #[test]
    fn metadata_settings_stale_expected_revision_is_explicit_without_write_or_job() {
        let sandbox = Sandbox::new("metadata-save-stale");
        let mut owner = super::super::tests::owner(&sandbox);
        let app = app(&owner);
        app.try_save_metadata(changed(), 9, 7).unwrap();
        owner.metadata_save_tick();
        assert!(
            owner
                .view
                .metadata
                .save_message
                .contains("Saved mapping changed")
        );
        assert!(!owner.view.metadata.save_pending);
        assert!(owner.settings_writer.writer.is_none());
        assert_eq!(owner.library.import_progress().request_id, 0);
    }
    #[test]
    fn metadata_settings_details_reject_selection_query_revision_and_hidden_replies() {
        let sandbox = Sandbox::new("metadata-details-stale");
        let mut owner = super::super::tests::owner(&sandbox);
        let track = TrackId::new(1).unwrap();
        owner.view.selected = Some(track);
        owner.metadata_visible(true);
        let key = DetailsKey {
            track: Some(track),
            query: 1,
            database: 0,
            registry: None,
            selection: owner.metadata.selection,
        };
        // Actual retired/unavailable envelopes cannot erase a later valid page or
        // publish against A -> B -> A, query replacement, DB revision or hiding.
        for current in [
            DetailsKey {
                selection: key.selection + 1,
                ..key
            },
            DetailsKey { query: 2, ..key },
            DetailsKey { database: 1, ..key },
        ] {
            owner.metadata.pending = Some(PendingMetadata::Details { request: 7, key });
            owner.view.metadata.details_message = "newer selection".into();
            owner.metadata_reply(
                MetadataDetailsResult {
                    request_id: 7,
                    track: Some(track),
                    db_generation: current.database,
                    result: Ok(DetailsResponse::Unavailable),
                },
                current,
            );
            assert_eq!(&*owner.view.metadata.details_message, "newer selection");
            assert!(owner.metadata.pending.is_none());
        }
        owner.metadata.pending = Some(PendingMetadata::Details { request: 8, key });
        owner.metadata_visible(false);
        owner.metadata_reply(
            MetadataDetailsResult {
                request_id: 8,
                track: Some(track),
                db_generation: 0,
                result: Ok(DetailsResponse::Unavailable),
            },
            key,
        );
        assert_eq!(&*owner.view.metadata.details_message, "newer selection");
        assert!(owner.view.metadata.details.is_none());
    }
    #[test]
    fn metadata_settings_refresh_captures_saved_mapping_and_import_uses_new_save() {
        let sandbox = Sandbox::new("metadata-app-refresh");
        let root = crate::import::tests::music(&sandbox);
        crate::import::tests::tagged_wav(&root.join("first.wav"), "First");
        crate::import::tests::tagged_wav(&root.join("other.wav"), "Other");
        let mut owner = super::super::tests::owner(&sandbox);
        let app = app(&owner);
        owner.command(Command::Import(root.clone()));
        wait(|| owner.library.import_progress().retired);
        wait(|| {
            owner.metadata_save_tick();
            owner.view.fields.ready()
        });
        let (_, control) = owner.library.import_test_owners();
        let gate = control.hold_refresh_for_test(1);
        let held = gate.arm();
        owner.refresh_metadata(1);
        wait(|| gate.reached.load(Ordering::Acquire));
        let id = owner.library.metadata_refresh_progress().request_id;
        assert_eq!(owner.library.metadata_refresh_progress().committed, 1);
        let mut next = changed();
        next.artist.clear();
        app.try_save_metadata(next, 1, 22).unwrap();
        owner.metadata_save_tick();
        wait(|| {
            owner.metadata_save_tick();
            !owner.view.metadata.save_pending && owner.view.fields.ready()
        });
        assert_eq!(owner.view.metadata.saved.revision, 2);
        assert_eq!(
            owner.library.metadata_refresh_progress().mapping_revision,
            1
        );
        owner.command(Command::CancelImport);
        assert!(!control.cancelled_for_sql());
        owner.refresh_metadata(2);
        assert!(owner.view.metadata.refresh_message.contains("ImportBusy"));
        owner.cancel_metadata(id + 1);
        assert!(owner.view.metadata.cancel_requested.is_none());
        owner.cancel_metadata(id);
        assert_eq!(owner.view.metadata.cancel_requested, Some(id));
        assert!(!owner.library.metadata_refresh_progress().retired);
        drop(held);
        wait(|| owner.library.metadata_refresh_progress().retired);
        owner.metadata_tick();
        assert!(owner.view.metadata.cancel_requested.is_none());
        assert!(owner.view.metadata.refresh_message.contains("retired"));
        assert!(!owner.view.metadata.refresh_message.contains("Waiting"));
        assert_eq!(owner.library.metadata_refresh_progress().committed, 1);
        crate::import::tests::tagged_wav(&root.join("second.wav"), "Second");
        owner.command(Command::Import(root));
        wait(|| owner.library.import_progress().retired);
        assert_eq!(owner.library.import_progress().mapping_revision, 2);
        assert_eq!(
            owner.library.metadata_refresh_progress().mapping_revision,
            1
        );
        assert!(owner.playback.is_none());
        assert_eq!(owner.epoch, 0);
        app.request_close();
        owner.run();
    }
    #[test]
    fn metadata_settings_real_async_details_follow_latest_selection_without_preparation() {
        let sandbox = Sandbox::new("metadata-app-details");
        let root = crate::import::tests::music(&sandbox);
        crate::import::tests::tagged_wav(&root.join("first.wav"), "First");
        crate::import::tests::tagged_wav(&root.join("second.wav"), "Second");
        let mut owner = super::super::tests::owner(&sandbox);
        wait(|| {
            owner.metadata_save_tick();
            owner.view.fields.ready()
        });
        owner.command(Command::Import(root));
        wait(|| owner.library.import_progress().retired);
        let first = TrackId::new(1).unwrap();
        let second = TrackId::new(2).unwrap();
        owner.view.selected = Some(first);
        owner.metadata_visible(true);
        owner.metadata_tick();
        assert!(owner.metadata.pending.is_some());
        owner.view.selected = Some(second);
        owner.metadata_selection_changed();
        wait(|| {
            owner.metadata_tick();
            owner
                .view
                .metadata
                .details
                .as_ref()
                .is_some_and(|p| p.track == second)
        });
        let page = owner.view.metadata.details.as_ref().unwrap();
        // Dynamic fields expose each exact basis/receipt rather than relabeling
        // all fields with one aggregate settings revision.
        assert_eq!(page.applied_mapping_revision, None);
        assert!(page.admission.is_some());
        let title = page
            .field_states
            .iter()
            .find(|s| s.field == crate::library_fields::FieldId::TITLE)
            .unwrap();
        assert_eq!(
            title.state,
            crate::library_fields::snapshot::FieldState::MediaComplete
        );
        assert_eq!(
            title.basis.as_ref().unwrap(),
            &crate::library_fields::snapshot::ExtractionBasis::capture(
                &crate::library_fields::FieldRegistry::default(),
                crate::library_fields::FieldId::TITLE
            )
            .unwrap()
        );
        assert_eq!(
            title.receipt.as_ref().unwrap().adapter,
            crate::library_fields::FIELD_ADAPTER_ID
        );
        assert!(
            page.field_values
                .as_ref()
                .unwrap()
                .iter()
                .any(|v| v.field == crate::library_fields::FieldId::TITLE
                    && v.value.text == "Second")
        );
        assert!(owner.source.is_none());
        assert!(owner.selected_source.is_none());
        assert!(owner.playback.is_none());
        assert_eq!(owner.epoch, 0);
        owner.metadata_visible(false);
        owner.view.selected = Some(first);
        owner.metadata_selection_changed();
        for _ in 0..8 {
            owner.metadata_tick();
        }
        assert!(owner.view.metadata.details.is_none());
        assert!(owner.metadata.wanted.is_none());
        owner.metadata_visible(true);
        wait(|| {
            owner.metadata_tick();
            owner
                .view
                .metadata
                .details
                .as_ref()
                .is_some_and(|p| p.track == first)
        });
        assert!(
            owner
                .view
                .metadata
                .details
                .as_ref()
                .unwrap()
                .field_values
                .as_ref()
                .unwrap()
                .iter()
                .any(
                    |v| v.field == crate::library_fields::FieldId::TITLE && v.value.text == "First"
                )
        );
    }
}
impl Default for MetadataPresentation {
    fn default() -> Self {
        Self {
        saved: Arc::new(MetadataSettings::default()), save_request: 0, save_pending: false, save_durable: false, save_uncertain: false, save_readback_pending: false,
        save_message: "Artist fields are saved separately. Existing tracks change only after an explicit reread.".into(),
        refresh: ImportProgress::default(), refresh_message: "No metadata reread started this session.".into(), cancel_requested: None,
        details: None, information: None, information_message:"Nothing playing".into(), captured: None, capture_reply:None, details_request: 0, details_pending: false, details_message: "Select a track to inspect its selected metadata.".into(),
    }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DetailsKey {
    track: Option<TrackId>,
    query: u64,
    database: u64,
    registry: Option<crate::library_fields::projection::RegistryStamp>,
    selection: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PlayingContentKey {
    track: TrackId,
    database: u64,
    source_incarnation: u64,
    registry: u64,
    roles: u64,
    artist: Option<crate::library_fields::FieldId>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PlayingKey {
    content: PlayingContentKey,
    document: u64,
}
#[derive(Clone, Copy)]
enum PendingMetadata {
    Details { request: u64, key: DetailsKey },
    Summary { request: u64 },
    Playing { request: u64, key: PlayingKey },
}
impl PendingMetadata {
    fn request(&self) -> u64 {
        match self {
            Self::Details { request, .. }
            | Self::Summary { request }
            | Self::Playing { request, .. } => *request,
        }
    }
}
/// A streaming display prefix, never a second rich snapshot or candidate model.
struct LabelPrefix {
    text: String,
    remaining: usize,
    seen: bool,
}
impl LabelPrefix {
    fn new(scalars: usize) -> Self {
        Self {
            // Production canonical replies already carry bounded labels. Keep
            // legacy streaming storage lazy until that route supplies text.
            text: String::new(),
            remaining: scalars,
            seen: false,
        }
    }
    fn value(&mut self, value: &str) {
        if self.seen {
            self.append("; ");
        }
        self.append(value);
        self.seen = true;
    }
    fn append(&mut self, text: &str) {
        if self.text.capacity() == 0 && self.remaining != 0 && !text.is_empty() {
            self.text.reserve_exact(self.remaining * 4);
        }
        for character in text.chars().take(self.remaining) {
            self.text.push(character);
            self.remaining -= 1;
        }
    }
}
struct PlayingProjection {
    key: PlayingKey,
    after: u32,
    revision: Option<u64>,
    title: LabelPrefix,
    artist: LabelPrefix,
}
/// Configured SQL text, independent of a transport generation's reply envelope.
/// Only one bounded label and its admitted source and field basis are retained.
struct ConfiguredArtist {
    track: TrackId,
    database: u64,
    path_key: Vec<u8>,
    file_bytes: u64,
    modified_ns: i64,
    technical: Arc<crate::metadata::technical::Facts>,
    registry: u64,
    roles: u64,
    role: Option<crate::library_fields::FieldId>,
    text: Arc<str>,
}
impl PlayingProjection {
    fn new(key: PlayingKey) -> Self {
        Self {
            key,
            after: 0,
            revision: None,
            title: LabelPrefix::new(96),
            artist: LabelPrefix::new(48),
        }
    }
}
#[derive(Default)]
pub(super) struct MetadataRuntime {
    visible: bool,
    captured: Option<Arc<crate::metadata::artwork::DisplayTarget>>,
    capture_rejected:bool,
    selection: u64,
    key: Option<DetailsKey>,
    pending: Option<PendingMetadata>,
    wanted: Option<(u32, Option<u64>)>,
    summary_requested: bool,
    refresh_retirement_message: Option<(u64, Arc<str>)>,
    playing_content: Option<PlayingContentKey>,
    playing_key: Option<PlayingKey>,
    playing_wanted: Option<PlayingProjection>,
    configured_artist: Option<ConfiguredArtist>,
}
impl Application {
    /// Read only the retained complete attempt, using its original request ID.
    pub fn try_readback_metadata(&self, request_id: u64) -> Result<(), CommandAdmission> {
        let mut slot = self
            .shared
            .metadata_save
            .try_lock()
            .map_err(|_| CommandAdmission::Busy)?;
        if self.shared.closing.load(Ordering::Acquire) {
            return Err(CommandAdmission::Closed);
        }
        if slot.uncertain != Some(request_id) || request_id == 0 {
            return Err(CommandAdmission::Invalid);
        }
        slot.uncertain = None;
        slot.readback = Some(request_id);
        drop(slot);
        self.shared.wake.notify_one();
        Ok(())
    }
    /// Complete five-family registry edit against an exact captured baseline.
    /// The original settings owner validates full serialized size before I/O.
    pub fn try_save_fields(
        &self,
        _draft: crate::library_fields::FieldRegistry,
        _baseline: crate::library_fields::FieldRegistry,
        _request_id: u64,
    ) -> Result<(), CommandAdmission> {
        // A full registry draft/baseline alone cannot attest document currency.
        Err(CommandAdmission::Superseded)
    }
    pub fn try_save_fields_with_proof(
        &self,
        draft: crate::library_fields::FieldRegistry,
        baseline: crate::library_fields::FieldRegistry,
        request_id: u64,
        proof: FieldActionProof,
    ) -> Result<(), CommandAdmission> {
        if request_id == 0 {
            return Err(CommandAdmission::Invalid);
        }
        let draft =
            MetadataSettings::from_registry(draft).map_err(|_| CommandAdmission::Invalid)?;
        let baseline =
            MetadataSettings::from_registry(baseline).map_err(|_| CommandAdmission::Invalid)?;
        // Normalize/allocate before acquiring either admission lock.
        let draft = Box::new(draft);
        let baseline = Box::new(baseline);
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
        // Consistent order: settings save slot, then collection mailbox. Keep
        // both through insertion so the mirror gate cannot close in between.
        let mut mailbox = self
            .shared
            .collections
            .try_lock()
            .map_err(|_| CommandAdmission::Busy)?;
        let seal = mailbox
            .begin_field_save(request_id, Some(proof), true)
            .ok_or(CommandAdmission::Superseded)?;
        slot.reserved = true;
        slot.seal = Some(seal);
        slot.pending = Some(SaveRequest::Fields {
            id: request_id,
            seal,
            baseline,
            draft,
        });
        drop(mailbox);
        drop(slot);
        self.shared.wake.notify_one();
        Ok(())
    }
    /// One non-coalesced save slot; acceptance is never a durable-save receipt.
    pub fn try_save_metadata(
        &self,
        draft: MetadataSettings,
        expected: u64,
        request_id: u64,
    ) -> Result<(), CommandAdmission> {
        if request_id == 0 || draft.mapping().is_err() {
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
        // Retained legacy Artist-editor API still changes registered mappings.
        // It owns the same pending-save seal even before initial field admission.
        let mut mailbox = self
            .shared
            .collections
            .try_lock()
            .map_err(|_| CommandAdmission::Busy)?;
        let seal = mailbox
            .begin_field_save(request_id, None, false)
            .ok_or(CommandAdmission::Superseded)?;
        self.shared.eq_live_fence.invalidate();
        slot.reserved = true;
        slot.seal = Some(seal);
        slot.pending = Some(SaveRequest::Metadata {
            id: request_id,
            seal,
            expected,
            draft,
        });
        self.shared.wake.notify_one();
        Ok(())
    }
}
impl Owner {
    fn remember_configured_artist(&mut self, key: PlayingKey) {
        let Some((source, _, _)) = self.selected_source.as_ref() else {
            return;
        };
        if !self.view.fields.semantic_ready() {
            return;
        }
        self.metadata.configured_artist = Some(ConfiguredArtist {
            track: key.content.track,
            database: key.content.database,
            path_key: source.path_key.clone(),
            file_bytes: source.file_bytes,
            modified_ns: source.modified_ns,
            technical: source.technical.clone(),
            registry: key.content.registry,
            roles: key.content.roles,
            role: key.content.artist,
            text: self.view.playing_artist.clone(),
        });
    }
    fn configured_artist_current(&self, artist: &ConfiguredArtist) -> bool {
        let retained = self
            .queue_retained_display()
            .is_some_and(|display| display.member.track == artist.track);
        if self.view.library_failure.is_some()
            || self.view.sources.removing
            || self.shared.closing.load(Ordering::Acquire)
            || self.view.state != ApplicationState::Ready
            || self.library.database_generation() != artist.database
            || self.view.fields.stamp.map(|s| s.incarnation) != Some(artist.registry)
            || self.view.fields.registry.as_ref().map(|r| r.roles.revision) != Some(artist.roles)
            || self
                .view
                .fields
                .registry
                .as_ref()
                .and_then(|registry| registry.roles.artist)
                != artist.role
            || !self.view.fields.semantic_ready()
            || !(self.view.playing == Some(artist.track)
                || (self.view.playing.is_none() && retained))
        {
            return false;
        }
        self.selected_source
            .as_ref()
            .map_or(retained, |(source, _, _)| {
                source.anchor.id() == artist.track
                    && source.path_key == artist.path_key
                    && source.file_bytes == artist.file_bytes
                    && source.modified_ns == artist.modified_ns
                    && source.technical == artist.technical
            })
    }
    /// A pending refresh is not absence. Reply admission keeps its full PlayingKey.
    pub(super) fn reconcile_artist_role(&mut self) {
        if self.view.playing.is_none() && self.queue_retained_display().is_none() {
            self.metadata.configured_artist = None;
            self.view.playing_title = "".into();
            self.view.playing_artist = "".into();
            return;
        }
        let Some(registry) = &self.view.fields.registry else {
            self.metadata.configured_artist = None;
            self.view.playing_artist = "".into();
            return;
        };
        if registry.roles.artist.is_none() {
            self.metadata.configured_artist = None;
            self.view.playing_artist = crate::library_fields::ARTIST_DISABLED.into();
        } else if let Some(text) = self
            .metadata
            .configured_artist
            .as_ref()
            .filter(|artist| self.configured_artist_current(artist))
            .map(|artist| artist.text.clone())
        {
            self.view.playing_artist = text;
        } else {
            self.metadata.configured_artist = None;
            self.view.playing_artist = "".into();
        }
    }
    fn playing_content_key(&self) -> Option<PlayingContentKey> {
        if self.view.library_failure.is_some() || self.view.sources.removing {
            return None;
        }
        let track = self.view.playing?;
        let source = self.selected_source.as_ref()?;
        if source.0.anchor.id() != track {
            return None;
        }
        // The committed display source owns this read across seeks and pauses.
        Some(PlayingContentKey {
            track,
            database: self.library.database_generation(),
            source_incarnation: self.artwork_serial,
            registry: self.view.fields.stamp.map_or(0, |s| s.incarnation),
            roles: self
                .view
                .fields
                .registry
                .as_ref()
                .map_or(0, |r| r.roles.revision),
            artist: self
                .view
                .fields
                .registry
                .as_ref()
                .and_then(|registry| registry.roles.artist),
        })
    }
    fn playing_metadata_key(&self, content: PlayingContentKey) -> Option<PlayingKey> {
        // Reads and replies still belong to the exact acknowledged document.
        // Registry-free fixtures retain their separate streaming route.
        let document = match self.view.fields.document_sync {
            fields::FieldDocumentSync::Synced { serial } => serial,
            _ if self.view.fields.registry.is_some() => return None,
            _ => 0,
        };
        Some(PlayingKey { content, document })
    }
    fn playing_metadata_reply(&mut self, key: PlayingKey, reply: MetadataDetailsResult) {
        if self
            .playing_content_key()
            .and_then(|content| self.playing_metadata_key(content))
            != Some(key)
            || reply.track != Some(key.content.track)
            || reply.db_generation != key.content.database
        {
            return;
        }
        let Some(mut projection) = self.metadata.playing_wanted.take().filter(|p| p.key == key)
        else {
            return;
        };
        if let Ok(DetailsResponse::Canonical(page)) = reply.result.as_ref() {
            if let Some(page) = page.as_ref().filter(|p| p.track == key.content.track) {
                self.view.playing_title = if page.title.is_empty() {
                    bounded_transport_text(
                        &self
                            .selected_source
                            .as_ref()
                            .unwrap()
                            .0
                            .path
                            .file_stem()
                            .unwrap_or_default()
                            .to_string_lossy(),
                        96,
                    )
                } else {
                    page.title.as_str().into()
                };
                self.view.playing_artist = page.artist.as_str().into();
                self.view.metadata.information = page.information.clone();
                self.view.metadata.information_message = match page.information_error.as_ref() {
                    Some(error) => bounded_error(&format!(
                        "Information unavailable; open Details. {error}"
                    )),
                    None if page.information.is_some() => "".into(),
                    None => "Information is unavailable. Open Details to inspect this track.".into(),
                };
                self.remember_configured_artist(key);
            } else {
                self.view.metadata.information_message =
                    "The current track is no longer available in the library.".into();
            }
            return;
        }
        let page = match reply.result {
            Ok(DetailsResponse::Page(page)) => page,
            result => {
                // A current terminal reply retires this demand. Diagnose it
                // without relabeling last-good text or retrying on every tick.
                self.view.metadata.information_message = match result {
                    Err(error) => bounded_error(&format!(
                        "Information could not be loaded: {error}. Open Details to inspect this track."
                    )),
                    Ok(DetailsResponse::Retired) =>
                        "Information changed during loading. Open Details for the current snapshot.".into(),
                    Ok(DetailsResponse::Unavailable) =>
                        "The current track is no longer available in the library.".into(),
                    _ => "Information is unavailable. Open Details to inspect this track.".into(),
                };
                return;
            }
        };
        if page.track != key.content.track
            || page.db_generation != key.content.database
            || page.applied_mapping_revision.is_none()
            || projection
                .revision
                .is_some_and(|revision| revision != page.metadata_revision)
        {
            return;
        }
        projection.revision = Some(page.metadata_revision);
        let mut past_artist = false;
        for value in &page.values {
            match value.field {
                FieldId::Title => projection.title.value(&value.value.text),
                FieldId::Artist
                    if self
                        .view
                        .metadata
                        .saved
                        .registry
                        .field(crate::library_fields::FieldId::ARTIST)
                        .is_some() =>
                {
                    projection.artist.value(&value.value.text)
                }
                _ => past_artist = true,
            }
        }
        if !past_artist
            && projection.artist.remaining != 0
            && let Some(after) = page
                .next_after_value
                .filter(|after| *after > projection.after)
        {
            projection.after = after;
            self.metadata.playing_wanted = Some(projection);
            return;
        }
        self.view.playing_title = if projection.title.seen {
            projection.title.text.into()
        } else {
            // The retained playing source supplies display-only filename fallback.
            // No pathname reopen, decoder preparation or transport command occurs.
            bounded_transport_text(
                &self
                    .selected_source
                    .as_ref()
                    .unwrap()
                    .0
                    .path
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy(),
                96,
            )
        };
        self.view.playing_artist = projection.artist.text.into();
        self.remember_configured_artist(key);
    }
    pub(super) fn refresh_metadata(&mut self, expected: u64) {
        if expected != self.view.metadata.saved.revision
            || self.view.metadata.save_pending
            || !self.view.fields.ready()
            || self
                .shared
                .metadata_save
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .reserved
        {
            self.view.metadata.refresh_message =
                "Wait for Save to finish, then reread using the saved fields.".into();
            return;
        }
        match self
            .view
            .metadata
            .saved
            .registry()
            .map_err(|_| Admission::InvalidOffset)
            .and_then(|mapping| {
                self.library
                    .try_refresh_fields_watching(mapping, self.view.playing)
            }) {
            Ok(id) => {
                self.view.metadata.cancel_requested = None;
                self.view.metadata.refresh = self.library.metadata_refresh_progress();
                self.view.metadata.refresh_message =
                    format!("Metadata reread {id} accepted using saved revision {expected}.")
                        .into();
            }
            Err(error) => {
                self.view.metadata.refresh_message = bounded_error(&format!(
                    "Metadata reread was not accepted: {error:?}. Import, reread or source removal may still be retiring; wait and try again."
                ));
            }
        }
    }
    pub(super) fn cancel_metadata(&mut self, id: u64) {
        if self.library.cancel_metadata_refresh(id) {
            self.view.metadata.cancel_requested = Some(id);
            self.view.metadata.refresh_message = "Cancellation requested. Waiting for the current read and database work to retire; committed changes remain.".into();
        }
    }
    pub(super) fn capture_metadata(&mut self, target: Arc<crate::metadata::artwork::DisplayTarget>) {
        let admitted=self.view.artwork_target.as_deref()==Some(target.as_ref())
            && self.library.database_generation()==target.database && self.view.playing==Some(target.track)
            && self.selected_source.as_ref().is_some_and(|(source,_,_)|source.anchor.id()==target.track && source.path_key==target.source.object_key && source.file_bytes==target.source.size && source.modified_ns==target.source.mtime_ns);
        self.view.metadata.capture_reply=Some((target.clone(),admitted));
        self.view.metadata.captured=admitted.then(||target.clone());
        self.metadata.captured=Some(target);
        self.metadata.capture_rejected = !admitted;
        self.metadata.selection=self.metadata.selection.wrapping_add(1);
        self.metadata.visible=admitted;
        self.view.metadata.details=None;self.view.metadata.details_request=0;self.view.metadata.details_pending=false;
        self.metadata.wanted=admitted.then_some((0,None));
        self.view.metadata.details_message=if admitted {"Loading captured track metadata…"}else{"The displayed target changed before Details was admitted. Close Details and open the current target again."}.into();
    }
    pub(super) fn metadata_selection_changed(&mut self) {
        if self.metadata.captured.is_some() { return; }
        self.metadata.selection = self.metadata.selection.wrapping_add(1);
    }
    pub(super) fn metadata_visible(&mut self, visible: bool) {
        if self.metadata.visible != visible {
            self.metadata_selection_changed();
        }
        self.metadata.visible = visible && !self.metadata.capture_rejected;
        if !visible {
            self.metadata.captured = None;
            self.view.metadata.captured = None;
            self.view.metadata.capture_reply=None;self.metadata.capture_rejected=false;
            self.view.metadata.details = None;
            self.view.metadata.details_request = 0;
            self.view.metadata.details_pending = false;
            self.metadata.key = None;
            self.metadata.wanted = None;
            // The private pending envelope still owns the original SQL result.
            // Dismissal retires frontend authority, not backend reservations.
        } else if !self.metadata.capture_rejected && self.view.metadata.details.is_none() {
            self.metadata.wanted = Some((0, None));
        }
    }
    pub(super) fn metadata_page(&mut self, next: bool, request: u64) {
        if !self.metadata.visible
            || self.metadata.pending.is_some()
            || request != self.view.metadata.details_request
        {
            return;
        }
        if next {
            if request == self.view.metadata.details_request
                && let Some(page) = &self.view.metadata.details
                && let Some(after) = page.next_after_value
            {
                self.metadata.wanted = Some((after, Some(page.metadata_revision)));
            }
        } else {
            self.metadata.wanted = Some((0, None));
        }
    }
    pub(super) fn retire_metadata_requests(&mut self, error: &str) {
        // Fatal library failure is sticky for this owner. Retire frontend demand
        // without clearing a backend slot that may still have an in-flight reply.
        self.metadata.pending = None;
        self.metadata.wanted = None;
        self.metadata.key = None;
        self.view.metadata.information=None;
        self.view.metadata.information_message =
            bounded_error(&format!("Information unavailable: {error}"));
        self.metadata.playing_content = None;
        self.metadata.playing_key = None;
        self.metadata.playing_wanted = None;
        self.metadata.configured_artist = None;
        self.view.metadata.details = None;
        self.view.metadata.details_request = 0;
        self.view.metadata.details_pending = false;
        self.view.metadata.details_message =
            bounded_error(&format!("Selected metadata unavailable: {error}"));
        if self.view.metadata.refresh.request_id == 0 {
            self.view.metadata.refresh_message =
                bounded_error(&format!("Metadata history unavailable: {error}"));
        }
    }
    // Observation only: safe during shutdown and after the original owners join.
    // Never schedule Save, details, summary or playing-label work from here.
    pub(super) fn observe_metadata_refresh(&mut self) {
        let error = self.view.library_read.error.clone();
        self.view.library_read = self.library.library_read_view();
        if self.view.library_read.error.is_none() {
            self.view.library_read.error = error;
        }
        let progress = self.library.metadata_refresh_progress();
        if progress.request_id != 0 {
            let previous = self.view.metadata.refresh;
            self.view.metadata.refresh = progress;
            // Retain one request-scoped message receipt after cancel retirement.
            // Any replacement feedback owns its text, including Busy/rejections.
            let owns_message = self
                .metadata
                .refresh_retirement_message
                .as_ref()
                .is_some_and(|(request, message)| {
                    *request == progress.request_id
                        && Arc::ptr_eq(message, &self.view.metadata.refresh_message)
                });
            if !owns_message {
                self.metadata.refresh_retirement_message = None;
            }
            let cancelled = progress.retired
                && self.view.metadata.cancel_requested == Some(progress.request_id);
            if cancelled {
                self.view.metadata.cancel_requested = None;
            }
            let displayed = |p: ImportProgress| {
                (
                    p.status,
                    p.processed,
                    p.target,
                    p.committed,
                    p.errors,
                    p.offline,
                    p.stale,
                )
            };
            if cancelled
                || (progress.retired && owns_message && displayed(previous) != displayed(progress))
            {
                self.view.metadata.refresh_message = format!(
                    "Metadata reread {} retired: {:?}. {} / {} processed; {} committed; {} errors; {} offline; {} stale; {} remaining. Committed changes remain.",
                    progress.request_id, progress.status, progress.processed, progress.target,
                    progress.committed, progress.errors, progress.offline, progress.stale,
                    progress.target.saturating_sub(progress.processed)
                ).into();
                self.metadata.refresh_retirement_message = Some((
                    progress.request_id,
                    self.view.metadata.refresh_message.clone(),
                ));
            }
        }
    }
    pub(super) fn metadata_tick(&mut self) {
        self.metadata_save_tick();
        self.observe_metadata_refresh();
        if let Some(error) = self.library.try_terminal() {
            self.library_terminated(error);
        }
        if self.view.library_failure.is_some() {
            return;
        }
        let content = self.playing_content_key();
        let playing = content.and_then(|content| self.playing_metadata_key(content));
        // Keep the last summary while an unrelated settings write changes only
        // the document used to admit new reads.
        if self.metadata.playing_content != content {
            self.metadata.playing_content = content;
            self.view.metadata.information = None;
            self.view.metadata.information_message = if playing.is_some() {
                ""
            } else if self.view.playing.is_some() {
                "Information is waiting for the current source and library settings."
            } else {
                "Nothing playing"
            }
            .into();
        }
        if self.metadata.playing_key != playing {
            self.metadata.playing_key = playing;
            if playing.is_some() && self.view.metadata.information.is_none() {
                self.view.metadata.information_message = "".into();
            }
            self.metadata.playing_wanted = playing.map(PlayingProjection::new);
        }
        let key = DetailsKey {
            track: self.metadata.captured.as_ref().map(|t| t.track).or(self.view.selected),
            query: if self.metadata.captured.is_some() { 0 } else { self.view.query_generation },
            database: self.library.database_generation(),
            registry: self.view.fields.stamp,
            selection: self.metadata.selection,
        };
        if !self.metadata.visible {
            self.metadata.key = None;
        } else if self.metadata.key != Some(key) {
            self.metadata.key = Some(key);
            self.view.metadata.details = None;
            self.view.metadata.details_message = if self.metadata.capture_rejected {
                "The displayed target changed before Details was admitted. Close Details and open the current target again."
            } else if key.track.is_some() {
                "Selected metadata changed; loading the current snapshot…"
            } else {
                "Select a track to inspect its selected metadata."
            }
            .into();
            self.metadata.wanted =
                (self.metadata.visible && key.track.is_some()).then_some((0, None));
        }
        if let Some(reply) = self.library.poll_metadata_details() {
            self.metadata_reply(reply, key);
        }
        if self.metadata.pending.is_none() && self.view.library_failure.is_none() {
            if let Some(projection) = self.metadata.playing_wanted.as_ref() {
                let key = projection.key;
                let request = self.next_request();
                match self.library.try_canonical_metadata(key.content.track, request) {
                    Ok(()) => {
                        self.metadata.pending = Some(PendingMetadata::Playing { request, key })
                    }
                    Err(Admission::QueueFull) => {}
                    Err(error) => {
                        self.metadata.playing_wanted = None;
                        self.view.metadata.information_message = bounded_error(&format!(
                            "Information request was not accepted: {error:?}. Open Details to inspect this track."
                        ));
                    }
                }
            } else if let (true, Some(track), Some((after, expected))) =
                (self.metadata.visible, key.track, self.metadata.wanted)
            {
                let request = self.next_request();
                match self
                    .library
                    .try_metadata_details_captured(track, after, expected, request,self.metadata.captured.clone())
                {
                    Ok(()) => {
                        self.metadata.pending = Some(PendingMetadata::Details { request, key });
                        self.metadata.wanted = None;
                        self.view.metadata.details_pending = true;
                    }
                    Err(Admission::QueueFull) => {}
                    Err(error) => {
                        self.metadata.wanted = None;
                        self.view.metadata.details_message = bounded_error(&format!(
                            "Selected metadata unavailable: {error:?}. Retry explicitly."
                        ));
                    }
                }
            } else if !self.metadata.summary_requested {
                let request = self.next_request();
                if self.library.try_metadata_refresh_summary(request).is_ok() {
                    self.metadata.summary_requested = true;
                    self.metadata.pending = Some(PendingMetadata::Summary { request });
                }
            }
        }
    }
    fn metadata_reply(&mut self, reply: MetadataDetailsResult, current: DetailsKey) {
        // A terminal may publish between the tick's observation and this reply.
        // Preserve its cause rather than accepting a retired success or error.
        if let Some(error) = self.library.try_terminal() {
            self.library_terminated(error);
        }
        if self.view.library_failure.is_some() {
            return;
        }
        let Some(pending) = self.metadata.pending.as_ref() else {
            return;
        };
        if reply.request_id != pending.request() {
            return;
        }
        let pending = self.metadata.pending.take().unwrap();
        if let PendingMetadata::Playing { key, .. } = pending {
            self.playing_metadata_reply(key, reply);
            return;
        }
        if matches!(pending, PendingMetadata::Summary { .. }) {
            if self.view.metadata.refresh.request_id == 0 {
                match reply.result {
                    Ok(DetailsResponse::Summary(Some(summary))) => {
                        let status = match summary.status {
                            0 => "interrupted before retirement was recorded",
                            1 => "complete",
                            2 => "cancelled",
                            3 => "incomplete or failed",
                            4 => "interrupted",
                            _ => "unknown",
                        };
                        self.view.metadata.refresh_message = format!("Previous reread {}: {}; revision {}; {} / {} processed, {} committed, {} errors, {} offline, {} stale. No automatic resume.",summary.job_id,status,summary.mapping_revision,summary.processed,summary.target,summary.committed,summary.errors,summary.offline,summary.stale).into();
                    }
                    Err(error) => {
                        self.view.metadata.refresh_message =
                            bounded_error(&format!("Metadata reread history unavailable: {error}"));
                    }
                    _ => {}
                }
            }
            return;
        }
        let PendingMetadata::Details { request, key } = pending else {
            return;
        };
        self.view.metadata.details_pending = false;
        if key != current
            || reply.track != current.track
            || reply.db_generation != current.database
            || !self.metadata.visible
        {
            return;
        }
        self.view.metadata.details_request = request;
        match reply.result {
            Ok(DetailsResponse::Page(page))
                if Some(page.track) == current.track && page.db_generation == current.database =>
            {
                let applied = page
                    .applied_mapping_revision
                    .map(|r| r.to_string())
                    .unwrap_or_else(|| "unavailable".into());
                let attempted = page
                    .attempted_mapping_revision
                    .map(|r| r.to_string())
                    .unwrap_or_else(|| "unavailable".into());
                let status = match page.attempt_status {
                    Some(AttemptStatus::Complete) => "complete",
                    Some(AttemptStatus::Partial) => "partial; last good values retained",
                    Some(AttemptStatus::Failed) => "failed; last good values retained",
                    Some(AttemptStatus::Offline) => "offline; last good values retained",
                    Some(AttemptStatus::SourceChanged) => {
                        "source changed; last good values retained"
                    }
                    Some(AttemptStatus::Limit) => "limit reached; last good values retained",
                    None => "not read",
                };
                self.view.metadata.details_message = format!("Selected snapshot mapping {applied}. Latest attempt mapping {attempted}: {status}. Metadata revision {}. {}",page.metadata_revision,page.adapter.as_deref().unwrap_or("No complete selected snapshot; values unavailable.")).into();
                if let Some(diagnostic) = &page.diagnostic {
                    self.view.metadata.details_message = format!("{}\n{diagnostic}", self.view.metadata.details_message).into();
                }
                self.view.metadata.details = Some(Arc::new(page));
            }
            Ok(DetailsResponse::Retired) => {
                self.view.metadata.details = None;
                self.view.metadata.details_message =
                    "Metadata changed during the request. Retry to load the current snapshot."
                        .into();
            }
            Ok(DetailsResponse::Unavailable) => {
                self.view.metadata.details = None;
                self.view.metadata.details_message =
                    "The selected track is no longer registered.".into();
            }
            Err(error) => {
                self.view.metadata.details_message = bounded_error(&format!(
                    "Metadata details failed: {error}. Retry explicitly."
                ));
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod integrated_review {
    use super::*;
    use crate::test_support::Sandbox;
    use std::time::Instant;

    #[track_caller]
    fn wait(mut predicate: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(15);
        while !predicate() {
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
    }

    #[test]
    fn integrated_review_cancel_retirement_removes_waiting_message() {
        let sandbox = Sandbox::new("review-cancel-terminal-message");
        let root = crate::import::tests::music(&sandbox);
        crate::import::tests::tagged_wav(&root.join("first.wav"), "First");
        crate::import::tests::tagged_wav(&root.join("second.wav"), "Second");
        let mut owner = super::super::tests::owner(&sandbox);
        wait(|| {
            owner.metadata_save_tick();
            owner.view.fields.ready()
        });
        owner.command(Command::Import(root));
        wait(|| owner.library.import_progress().retired);
        let (_, control) = owner.library.import_test_owners();
        let gate = control.hold_refresh_for_test(1);
        let held = gate.arm();
        owner.refresh_metadata(1);
        wait(|| gate.reached.load(Ordering::Acquire));
        let id = owner.library.metadata_refresh_progress().request_id;
        owner.cancel_metadata(id);
        owner.metadata_tick();
        assert_eq!(owner.view.metadata.cancel_requested, Some(id));
        assert!(!owner.view.metadata.refresh.retired);
        drop(held);
        wait(|| owner.library.metadata_refresh_progress().retired);
        owner.metadata_tick();
        let p = owner.view.metadata.refresh;
        let message = owner.view.metadata.refresh_message.to_string();
        assert!(p.retired);
        assert_eq!(p.committed, 1);
        assert_eq!(p.processed, 1);
        assert_eq!(p.target, 2);
        assert!(owner.view.metadata.cancel_requested.is_none());
        println!(
            "REVIEW retired={} status={:?} processed={} target={} committed={} message={message:?}",
            p.retired, p.status, p.processed, p.target, p.committed
        );
        drop(owner);
        assert!(
            !message.contains("Waiting"),
            "Retired job still tells the user it is waiting: {message}"
        );
    }

    #[test]
    fn repeat_save_keeps_playing_metadata_during_and_after_field_mirror_ack() {
        use crate::library_fields::information::{Budget, Information};
        use crate::metadata::artwork::SourceObservation;

        let sandbox = Sandbox::new("repeat-playing-metadata");
        let mut owner = super::super::tests::owner(&sandbox);
        wait(|| {
            owner.metadata_save_tick();
            owner.view.fields.actions_current()
        });
        let source = super::super::tests::wav(&sandbox.paths.root().join("track.wav"));
        let observation = SourceObservation {
            object_key: source.path_key.clone(),
            size: source.file_bytes,
            mtime_ns: source.modified_ns,
        };
        let pin = std::fs::File::open(&source.path).unwrap();
        owner.view.playing = Some(source.anchor.id());
        let format = DecoderFormat {
            sample_rate: 48000,
            channels: 2,
            bits_per_sample: 16,
            total_frames: 64,
        };
        owner.selected_source = Some((source, format, pin));
        let content = owner.playing_content_key().unwrap();
        let key = owner.playing_metadata_key(content).unwrap();
        let info = Arc::new(Information {
            admission: Budget::default().reserve().unwrap(),
            track: content.track,
            revision: 1,
            database: content.database,
            source: observation,
            roles: owner.view.fields.registry.as_ref().unwrap().information_roles(),
            values: Vec::new(),
        });
        owner.metadata.playing_content = Some(content);
        owner.metadata.playing_key = Some(key);
        owner.view.metadata.information = Some(info.clone());
        owner.view.metadata.information_message = "".into();
        owner.view.playing_artist = "演奏者".into();
        owner.remember_configured_artist(key);

        let gate = owner.library.field_mirror_gate();
        let hold = gate.arm();
        let mut draft = owner.saved_playback_preferences();
        draft.repeat_mode = settings::RepeatMode::One;
        owner.start_playback_preferences_save(1, draft.revision, draft).unwrap();
        wait(|| {
            owner.metadata_tick();
            gate.reached.load(Ordering::Acquire)
        });
        assert!(!owner.view.fields.actions_current());
        assert!(owner.metadata.playing_key.is_none());
        assert!(Arc::ptr_eq(owner.view.metadata.information.as_ref().unwrap(), &info));
        assert!(owner.view.metadata.information_message.is_empty());
        owner.reconcile_artist_role();
        assert_eq!(&*owner.view.playing_artist, "演奏者");

        drop(hold);
        wait(|| {
            owner.metadata_tick();
            owner.view.fields.actions_current()
        });
        assert_ne!(owner.metadata.playing_key, Some(key));
        assert!(Arc::ptr_eq(owner.view.metadata.information.as_ref().unwrap(), &info));
        owner.reconcile_artist_role();
        assert_eq!(&*owner.view.playing_artist, "演奏者");

        owner.view.playing = None;
        owner.metadata_tick();
        assert!(owner.view.metadata.information.is_none());
        owner.reconcile_artist_role();
        assert!(owner.view.playing_artist.is_empty());
        owner.shared.closing.store(true, Ordering::Release);
        owner.run();
        assert!(owner.view.shutdown_error.is_none());
    }

    #[test]
    fn metadata_repair_now_playing_streaming_title_artist_and_stale_envelopes() {
        use crate::metadata::text::{Family, SelectedValue, Selector};
        use crate::worker::MetadataDetailValue;
        let sandbox = Sandbox::new("metadata-label-envelope");
        let source = super::super::tests::wav(&sandbox.paths.root().join("fallback.wav"));
        let id = source.anchor.id();
        let format = DecoderFormat {
            sample_rate: 48000,
            channels: 2,
            bits_per_sample: 16,
            total_frames: 64,
        };
        let output = Arc::new(super::super::correction_tests::Simulation::default());
        let mut owner = super::super::tests::owner(&sandbox);
        let mut playback = super::super::correction_tests::create_playback(
            output,
            owner.audio_engine.handle(),
            OpenRequest {
                mode: OutputMode::Exclusive,
                endpoint: EndpointPolicy::Default,
                exclusive_format: Some(ExclusiveFormat::Pcm16.native(format)),
            },
        )
        .unwrap();
        super::super::correction_tests::play_test_source(
            &mut owner,
            &mut playback,
            &source.path,
            format,
        );
        wait(|| playback.snapshot().source_session != 0);
        owner.view.playing = Some(id);
        let pin = std::fs::File::open(&source.path).unwrap();
        owner.selected_source = Some((source, format, pin));
        owner.playback = Some(playback);
        let content = owner.playing_content_key().unwrap();
        let key = owner.playing_metadata_key(content).unwrap();
        let selected = DetailsKey {
            track: None,
            query: 0,
            database: content.database,
            registry: owner.view.fields.stamp,
            selection: 0,
        };
        let value = |field, text: &str, ordinal| MetadataDetailValue {
            index: ordinal + u32::from(field == FieldId::Artist),
            field,
            ordinal,
            value: SelectedValue {
                text: text.into(),
                selector: Selector::new(Family::RiffInfo, "INAM", None).unwrap(),
                id3_version: None,
                typed: None,
                warnings: vec![],
            },
        };
        let page = |request, key: PlayingKey, values, next| MetadataDetailsResult {
            request_id: request,
            track: Some(key.content.track),
            db_generation: key.content.database,
            result: Ok(DetailsResponse::Page(MetadataDetails {
                admission: None,
                field_values: None,
                field_states: Vec::new(),
                mixed_provenance: false,
                technical_observation: None,
                track: key.content.track,
                db_generation: key.content.database,
                metadata_revision: 1,
                snapshot_revision: Some(1),
                applied_file_bytes: None,
                applied_modified_ns: None,
                applied_mapping_revision: Some(1),
                adapter: None,
                attempted_mapping_revision: Some(1),
                diagnostic: None,
                attempt_status: Some(AttemptStatus::Complete),
                values,
                next_after_value: next,
                retired: false,
            })),
        };
        owner.view.playing_title = "Old title".into();
        owner.view.playing_artist = "Old artist".into();
        owner.metadata.playing_wanted = Some(PlayingProjection::new(key));
        owner.metadata.pending = Some(PendingMetadata::Playing { request: 10, key });
        owner.metadata_reply(
            page(11, key, vec![value(FieldId::Title, "Rejected", 0)], None),
            selected,
        );
        assert!(owner.metadata.pending.is_some());
        assert_eq!(&*owner.view.playing_title, "Old title");
        owner.metadata_reply(
            page(
                10,
                key,
                vec![value(FieldId::Title, "Current title 曲", 0)],
                Some(1),
            ),
            selected,
        );
        assert_eq!(&*owner.view.playing_title, "Old title");
        assert_eq!(
            owner.metadata.playing_wanted.as_ref().unwrap().revision,
            Some(1)
        );
        owner.metadata.pending = Some(PendingMetadata::Playing { request: 12, key });
        owner.metadata_reply(
            page(
                12,
                key,
                vec![
                    value(FieldId::Artist, "AC/DC", 0),
                    value(FieldId::Artist, "演奏者", 1),
                ],
                None,
            ),
            selected,
        );
        assert_eq!(&*owner.view.playing_title, "Current title 曲");
        assert_eq!(&*owner.view.playing_artist, "AC/DC; 演奏者");
        for captured in [
            PlayingKey {
                content: PlayingContentKey {
                    track: TrackId::new(2).unwrap(),
                    ..content
                },
                ..key
            },
            PlayingKey {
                content: PlayingContentKey {
                    database: content.database + 1,
                    ..content
                },
                ..key
            },
            PlayingKey {
                content: PlayingContentKey {
                    source_incarnation: content.source_incarnation + 1,
                    ..content
                },
                ..key
            },
            PlayingKey {
                content: PlayingContentKey {
                    roles: content.roles + 1,
                    ..content
                },
                ..key
            },
            PlayingKey {
                document: key.document + 1,
                ..key
            },
        ] {
            owner.metadata.playing_wanted = Some(PlayingProjection::new(captured));
            owner.metadata.pending = Some(PendingMetadata::Playing {
                request: 13,
                key: captured,
            });
            owner.metadata_reply(
                page(13, captured, vec![value(FieldId::Title, "Stale", 0)], None),
                selected,
            );
            assert_eq!(&*owner.view.playing_title, "Current title 曲");
        }
        // Complete empty title uses the retained filename; artist is cleared.
        owner.metadata.playing_wanted = Some(PlayingProjection::new(key));
        owner.metadata.pending = Some(PendingMetadata::Playing { request: 14, key });
        owner.metadata_reply(page(14, key, vec![], None), selected);
        assert_eq!(&*owner.view.playing_title, "fallback");
        assert!(owner.view.playing_artist.is_empty());
        owner.view.playing = None;
        owner.close_output();
        owner.view.playing_title = "Nothing playing".into();
        owner.metadata.playing_wanted = Some(PlayingProjection::new(key));
        owner.metadata.pending = Some(PendingMetadata::Playing { request: 15, key });
        owner.metadata_reply(
            page(15, key, vec![value(FieldId::Title, "Removed", 0)], None),
            selected,
        );
        assert_eq!(&*owner.view.playing_title, "Nothing playing");
        owner.shared.closing.store(true, Ordering::Release);
        owner.run();
        assert!(owner.view.shutdown_error.is_none());
    }
}
