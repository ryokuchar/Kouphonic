//! Durable settings and SQL mirror have separate receipts/publication authority.
use super::collection_router::FieldActionProof;
use super::*;
#[cfg(test)]
use crate::library_fields::FieldId;
use crate::library_fields::{FieldRegistry, projection::RegistryStamp};
use crate::worker::fields::MirrorOutcome;
static NEXT_REGISTRY_PUBLICATION: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FieldApplyPhase {
    #[default]
    Initializing,
    Applying,
    Ready,
    Unavailable,
    RestartRequired,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FieldDocumentSync {
    #[default]
    Initializing,
    Synced {
        serial: u64,
    },
    Pending {
        serial: u64,
    },
    Uncertain {
        serial: u64,
    },
    Failed {
        serial: u64,
    },
}
#[derive(Clone, Debug)]
pub struct FieldPresentation {
    pub phase: FieldApplyPhase,
    pub stamp: Option<RegistryStamp>,
    pub registry: Option<Arc<FieldRegistry>>,
    /// Last exact SQL ACK, not a claim about today's durable file while pending.
    pub registry_document: Option<Arc<[u8]>>,
    pub document_sync: FieldDocumentSync,
    pub action_proof: Option<FieldActionProof>,
    pub message: Arc<str>,
}
impl Default for FieldPresentation {
    fn default() -> Self {
        Self {
            phase: FieldApplyPhase::Initializing,
            stamp: None,
            registry: None,
            registry_document: None,
            document_sync: FieldDocumentSync::Initializing,
            action_proof: None,
            message: "Admitting saved library fields…".into(),
        }
    }
}
impl FieldPresentation {
    pub fn semantic_ready(&self) -> bool {
        self.phase == FieldApplyPhase::Ready
            && self.stamp.is_some()
            && self.registry.is_some()
            && self.registry_document.as_ref().is_some_and(|document| {
                !document.is_empty() && document.len() <= crate::settings::MAX_SETTINGS_BYTES
            })
    }
    /// Compatibility alias for existing display/paging consumers. New intents
    /// must use actions_current and authoritative router proof validation.
    pub fn ready(&self) -> bool {
        self.semantic_ready()
    }
    pub fn actions_current(&self) -> bool {
        self.semantic_ready()
            && self.action_proof.is_some()
            && matches!(self.document_sync, FieldDocumentSync::Synced { .. })
    }
    pub fn action_proof(&self) -> Option<FieldActionProof> {
        self.actions_current()
            .then_some(self.action_proof)
            .flatten()
    }
}
struct Pending {
    ticket: Option<crate::worker::fields::InstallTicket>,
    document: Arc<[u8]>,
    registry: Arc<FieldRegistry>,
    settings: Box<Settings>,
    prior: Option<Arc<[u8]>>,
    readback: bool,
}
#[derive(Default)]
pub(super) struct Runtime {
    initialized: bool,
    pub(super) frontend: bool,
    seen: Option<(
        crate::library_fields::projection::ProjectionStamp,
        std::collections::VecDeque<crate::query::TrackId>,
    )>,
    wanted: Option<Box<Settings>>,
    desired: Option<Arc<[u8]>>,
    acknowledged: Option<Arc<[u8]>>,
    serial: u64,
    blocked: bool,
    shutdown_failure_reported: bool,
    rearm_after_save: bool,
    // Unknown original B remains owned even when latest desired is C.
    unresolved: Option<Pending>,
    pending: Option<Pending>,
}
impl Owner {
    pub(super) fn field_save_finished(&mut self) {
        self.settings_writer.field_mirror.rearm_after_save = true;
        self.reconcile_field_actions();
    }
    fn reconcile_field_actions(&mut self) {
        let runtime = &self.settings_writer.field_mirror;
        if !runtime.rearm_after_save {
            return;
        }
        if self.shared.closing.load(Ordering::Acquire) || runtime.blocked {
            self.settings_writer.field_mirror.rearm_after_save = false;
            self.view.fields.action_proof = None;
            return;
        }
        if runtime.pending.is_some() || runtime.wanted.is_some() || runtime.unresolved.is_some() {
            return;
        }
        if !self.view.fields.semantic_ready() {
            self.settings_writer.field_mirror.rearm_after_save = false;
            return;
        }
        let Some(serial) = self
            .shared
            .collections
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .unsealed_document_serial()
        else {
            return;
        };
        let exact = runtime
            .acknowledged
            .as_ref()
            .filter(|ack| {
                runtime.desired.as_deref() == Some(ack.as_ref())
                    && self.view.fields.registry_document.as_deref() == Some(ack.as_ref())
            })
            .cloned();
        let admitted = exact.as_ref().is_some_and(|ack| {
            settings::load_settings_owned(&self.paths, &self.installation)
                .and_then(|s| settings::serialized_settings(&s))
                .is_ok_and(|actual| actual.as_slice() == ack.as_ref())
        });
        if !admitted {
            self.settings_writer.field_mirror.rearm_after_save = false;
            self.fields_failed("Current acknowledged settings could not be re-admitted after Save; files preserved",false);
            return;
        }
        let proof = self.open_field_document_gate(serial, self.view.fields.stamp.unwrap());
        if let Some(proof) = proof {
            self.settings_writer.field_mirror.serial = serial;
            self.settings_writer.field_mirror.rearm_after_save = false;
            self.view.fields.document_sync = FieldDocumentSync::Synced { serial };
            self.view.fields.action_proof = Some(proof);
        }
    }
    pub(super) fn fields_saved(&mut self, settings: Settings) {
        // All parsing/normalization/allocation precedes the mailbox cut.
        let admitted = (|| {
            Ok::<_, io::Error>((
                settings::serialized_settings(&settings)?,
                settings.metadata.registry()?,
            ))
        })();
        let (bytes, registry) = match admitted {
            Ok(pair) => pair,
            Err(error) => {
                self.close_field_document_gate();
                self.fields_failed(&error.to_string(), false);
                return;
            }
        };
        let document: Arc<[u8]> = bytes.into();
        let runtime = &self.settings_writer.field_mirror;
        if runtime.desired.as_deref() == Some(document.as_ref())
            && (runtime.pending.is_some() || self.view.fields.actions_current())
        {
            return;
        }
        let compatible = self.view.fields.semantic_ready()
            && self
                .view
                .fields
                .registry_document
                .as_ref()
                .is_some_and(|old| {
                    crate::database::fields::documents_compatible(old, &document).unwrap_or(false)
                });
        // Closure and fresh-request insertion use the same existing mailbox lock.
        let Some(serial) = self.close_field_document_gate() else {
            self.fields_failed("Field document serial exhausted", false);
            return;
        };
        let runtime = &mut self.settings_writer.field_mirror;
        runtime.initialized = true;
        runtime.serial = serial;
        runtime.desired = Some(document);
        runtime.wanted = Some(Box::new(settings));
        if !compatible {
            self.view.fields = FieldPresentation {
                phase: FieldApplyPhase::Applying,
                ..Default::default()
            };
            if registry.roles.artist.is_none() {
                self.view.playing_artist = "".into();
            }
        }
        self.view.fields.action_proof = None;
        self.view.fields.document_sync = FieldDocumentSync::Pending { serial };
        self.view.fields.message = "Settings saved; synchronizing library document…".into();
    }
    fn fields_failed(&mut self, error: &str, uncertain: bool) {
        let runtime = &mut self.settings_writer.field_mirror;
        runtime.blocked |= uncertain;
        if !self.view.fields.semantic_ready() {
            self.view.fields = FieldPresentation {
                phase: FieldApplyPhase::Unavailable,
                ..Default::default()
            };
        }
        self.view.fields.action_proof = None;
        self.view.fields.document_sync = if uncertain {
            FieldDocumentSync::Uncertain {
                serial: runtime.serial,
            }
        } else {
            FieldDocumentSync::Failed {
                serial: runtime.serial,
            }
        };
        self.view.fields.message = bounded_error(&format!(
            "Settings saved; library document unavailable: {error}. Restart Kouphonic to retry field admission."
        ));
    }
    fn fields_acknowledged(&mut self, pending: Pending, ack: crate::worker::fields::RegistryAck) {
        if ack.document.as_slice() != pending.document.as_ref()
            || ack.presentation_revision != pending.registry.presentation_revision
            || ack.extraction_revision != pending.registry.extraction_revision
        {
            self.settings_writer.field_mirror.unresolved = Some(pending);
            self.fields_failed(
                "SQL acknowledgment did not match original saved document",
                true,
            );
            return;
        }
        let compatible = self.view.fields.semantic_ready()
            && self
                .view
                .fields
                .registry_document
                .as_ref()
                .is_some_and(|old| {
                    crate::database::fields::documents_compatible(old, &pending.document)
                        .unwrap_or(false)
                });
        self.settings_writer.field_mirror.acknowledged = Some(pending.document.clone());
        if compatible {
            self.view.fields.registry_document = Some(pending.document.clone());
            // A new complete-document ACK can leave the entire registry equal.
            // Keep its shared owner then; role-only compatibility still needs
            // the candidate whenever the registry value actually changed.
            if self.view.fields.registry.as_deref() != Some(pending.registry.as_ref()) {
                self.view.fields.registry = Some(pending.registry.clone());
            }
        }
        let current =
            self.settings_writer.field_mirror.desired.as_deref() == Some(pending.document.as_ref());
        if !current {
            return;
        }
        self.settings_writer.field_mirror.wanted = None;
        if !compatible {
            let Some(incarnation) = NEXT_REGISTRY_PUBLICATION
                .try_update(Ordering::AcqRel, Ordering::Acquire, |v| v.checked_add(1))
                .ok()
                .filter(|v| *v != 0)
            else {
                self.fields_failed("Registry publication identity exhausted", false);
                return;
            };
            self.view.fields = FieldPresentation {
                phase: FieldApplyPhase::Ready,
                stamp: Some(RegistryStamp {
                    incarnation,
                    presentation_revision: ack.presentation_revision,
                    extraction_revision: ack.extraction_revision,
                }),
                registry: Some(pending.registry),
                registry_document: Some(pending.document),
                ..Default::default()
            };
        }
        let serial = self.settings_writer.field_mirror.serial;
        self.view.fields.document_sync = FieldDocumentSync::Synced { serial };
        self.view.fields.message = "Saved library fields applied.".into();
        self.view.fields.action_proof =
            self.open_field_document_gate(serial, self.view.fields.stamp.unwrap());
        if self.view.fields.action_proof.is_some() {
            self.settings_writer.field_mirror.rearm_after_save = false;
        }
    }
    pub(super) fn fields_tick(&mut self) {
        if self
            .shared
            .collections
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .field_save_pending()
        {
            self.view.fields.action_proof = None;
        }
        self.reconcile_field_actions();
        if !self.settings_writer.field_mirror.initialized {
            match settings::load_settings_owned(&self.paths, &self.installation) {
                Ok(settings) => self.fields_saved(settings),
                Err(error) => {
                    self.settings_writer.field_mirror.initialized = true;
                    self.fields_failed(&error.to_string(), false);
                }
            }
        }
        // Disconnected ACK requires the original read-only outcome, never replay.
        // Retain a waiting readback across QueueFull until the old reservation
        // actually leaves Work; no blocking wait or replacement install occurs.
        let waiting = self
            .settings_writer
            .field_mirror
            .pending
            .as_ref()
            .is_some_and(|p| p.readback && p.ticket.as_ref().is_some_and(|t| t.finished()));
        if waiting {
            let p = self.settings_writer.field_mirror.pending.as_mut().unwrap();
            let original = p
                .ticket
                .take()
                .expect("retained original mirror reservation");
            match self
                .library
                .resolve_field_mirror(original, &p.settings, p.prior.clone())
            {
                Ok(ticket) => {
                    self.settings_writer
                        .field_mirror
                        .pending
                        .as_mut()
                        .unwrap()
                        .ticket = Some(ticket)
                }
                Err((Admission::QueueFull, ticket)) => {
                    self.settings_writer
                        .field_mirror
                        .pending
                        .as_mut()
                        .unwrap()
                        .ticket = Some(ticket);
                    return;
                }
                Err((error, ticket)) => {
                    self.settings_writer
                        .field_mirror
                        .pending
                        .as_mut()
                        .unwrap()
                        .ticket = Some(ticket);
                    self.settings_writer.field_mirror.unresolved =
                        self.settings_writer.field_mirror.pending.take();
                    self.fields_failed(
                        &format!("Original mirror readback unavailable: {error:?}"),
                        true,
                    );
                }
            }
        }
        let completion = self
            .settings_writer
            .field_mirror
            .pending
            .as_mut()
            .and_then(|p| p.ticket.as_mut())
            .and_then(|t| t.try_outcome());
        if let Some(result) = completion {
            let mut p = self.settings_writer.field_mirror.pending.take().unwrap();
            match result {
                Ok(MirrorOutcome::ExactCandidate(ack)) => self.fields_acknowledged(p, ack),
                Ok(MirrorOutcome::ExactPrior) => {
                    let newer = self.settings_writer.field_mirror.desired.as_deref()
                        != Some(p.document.as_ref());
                    if !newer {
                        self.settings_writer.field_mirror.wanted = None;
                        self.fields_failed("Original mirror did not commit", false);
                    }
                }
                Err(_) if !p.readback => {
                    p.readback = true;
                    self.view.fields.document_sync = FieldDocumentSync::Uncertain {
                        serial: self.settings_writer.field_mirror.serial,
                    };
                    self.settings_writer.field_mirror.pending = Some(p);
                    return;
                }
                _ => {
                    self.settings_writer.field_mirror.unresolved = Some(p);
                    self.fields_failed("Original mirror outcome remains unresolved", true);
                }
            }
        }
        if self.settings_writer.field_mirror.pending.is_some() {
            return;
        }
        if self.settings_writer.field_mirror.blocked {
            if self.shared.closing.load(Ordering::Acquire)
                && !self.settings_writer.field_mirror.shutdown_failure_reported {
                self.settings_writer.field_mirror.shutdown_failure_reported = true;
                self.fail_shutdown("Field mirror", "Original field mirror outcome unresolved; files preserved");
            }
            return;
        }
        let Some(settings) = self.settings_writer.field_mirror.wanted.take() else {
            return;
        };
        if self.shared.closing.load(Ordering::Acquire) {
            self.view.fields.action_proof = None;
            self.view.fields.document_sync = FieldDocumentSync::Failed {
                serial: self.settings_writer.field_mirror.serial,
            };
            self.view.fields.message =
                "Settings retained; library fields will be admitted on next launch.".into();
            if !self.view.fields.semantic_ready() {
                self.view.fields.phase = FieldApplyPhase::RestartRequired;
            }
            return;
        }
        match self.library.try_install_fields(&settings) {
            Ok(ticket) => {
                self.settings_writer.field_mirror.pending = Some(Pending {
                    ticket: Some(ticket),
                    document: self
                        .settings_writer
                        .field_mirror
                        .desired
                        .as_ref()
                        .unwrap()
                        .clone(),
                    registry: Arc::new(
                        settings
                            .metadata
                            .registry()
                            .expect("admitted field registry"),
                    ),
                    prior: self.settings_writer.field_mirror.acknowledged.clone(),
                    settings,
                    readback: false,
                });
            }
            Err(Admission::QueueFull) => self.settings_writer.field_mirror.wanted = Some(settings),
            Err(error) => self.fields_failed(&format!("Mirror admission failed: {error:?}"), false),
        }
    }
    pub(super) fn fields_pending(&self) -> bool {
        self.settings_writer.field_mirror.pending.is_some()
            || self.settings_writer.field_mirror.rearm_after_save
    }
    pub(super) fn field_mirror_unresolved(&self) -> bool {
        self.settings_writer.field_mirror.blocked
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::Sandbox;
    fn wait(mut f: impl FnMut() -> bool) {
        let start = std::time::Instant::now();
        while !f() {
            assert!(start.elapsed() < Duration::from_secs(15));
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
    fn metadata_roles_actual_save_keeps_collection_stamp_and_renews_exact_proof() {
        let sandbox = Sandbox::new("metadata-roles-two-ack");
        let mut owner = super::super::tests::owner(&sandbox);
        let application = app(&owner);
        wait(|| {
            owner.metadata_save_tick();
            owner.view.fields.actions_current()
        });
        let stamp = owner.view.fields.stamp;
        let original_registry = owner.view.fields.registry.clone().unwrap();
        let original = owner.view.fields.registry_document.clone().unwrap();
        let baseline = owner.view.metadata.saved.registry().unwrap();
        let mut draft = baseline.clone();
        draft.roles.artist = None;
        draft.roles.lyrics = None;
        let proof = owner.view.fields.action_proof().unwrap();
        let gate = owner.library.field_mirror_gate();
        let hold = gate.arm();
        application
            .try_save_fields_with_proof(draft, baseline, 2801, proof)
            .unwrap();
        wait(|| {
            owner.metadata_save_tick();
            gate.reached.load(Ordering::Acquire)
        });
        assert!(owner.view.metadata.save_durable);
        assert!(owner.view.fields.semantic_ready());
        assert!(!owner.view.fields.actions_current());
        assert_eq!(owner.view.fields.stamp, stamp);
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
        assert_eq!(
            owner
                .view
                .fields
                .registry_document
                .as_ref()
                .unwrap()
                .as_ref(),
            original.as_ref()
        );
        drop(hold);
        wait(|| {
            owner.metadata_save_tick();
            owner.view.fields.actions_current()
        });
        assert_eq!(owner.view.fields.stamp, stamp);
        assert_eq!(
            owner.view.fields.registry.as_ref().unwrap().roles.artist,
            None
        );
        assert!(!Arc::ptr_eq(&original_registry, owner.view.fields.registry.as_ref().unwrap()));
        assert!(original_registry.same_collection_definition(owner.view.fields.registry.as_ref().unwrap()));
        assert_eq!(
            owner.view.fields.registry.as_ref().unwrap().roles.lyrics,
            None
        );
        assert_ne!(
            owner
                .view
                .fields
                .registry_document
                .as_ref()
                .unwrap()
                .as_ref(),
            original.as_ref()
        );
        assert_ne!(owner.view.fields.action_proof().unwrap(), proof);
        let baseline = owner.view.metadata.saved.registry().unwrap();
        let mut next = baseline.clone();
        next.roles.same_folder_lyrics = false;
        assert_eq!(
            application.try_save_fields_with_proof(next, baseline, 2802, proof),
            Err(CommandAdmission::Superseded)
        );
        application.request_close();
        owner.run();
        assert!(owner.view.shutdown_error.is_none());
    }
    #[test]
    fn field_integration_durable_save_retires_authority_until_exact_sql_ack() {
        let sandbox = Sandbox::new("field-integration-two-ack");
        let mut owner = super::super::tests::owner(&sandbox);
        let application = app(&owner);
        wait(|| {
            owner.metadata_save_tick();
            owner.view.fields.actions_current()
        });
        let old = owner.view.fields.stamp.unwrap();
        let baseline = owner.view.metadata.saved.registry().unwrap();
        let mut draft = baseline.clone();
        draft.delete(FieldId::ARTIST).unwrap();
        owner.view.playing_artist = "Last-good Artist".into();
        let gate = owner.library.field_mirror_gate();
        let hold = gate.arm();
        let intent_proof = owner.view.fields.action_proof().unwrap();
        application
            .try_save_fields_with_proof(draft, baseline, 901, intent_proof)
            .unwrap();
        wait(|| {
            owner.metadata_save_tick();
            !owner.view.metadata.save_pending && owner.view.metadata.save_request == 901
        });
        wait(|| {
            owner.metadata_save_tick();
            gate.reached.load(Ordering::Acquire)
        });
        assert_eq!(owner.view.fields.phase, FieldApplyPhase::Applying);
        assert!(owner.view.fields.stamp.is_none());
        assert!(owner.view.fields.registry.is_none());
        assert!(owner.view.fields.registry_document.is_none());
        assert!(owner.view.playing_artist.is_empty());
        let saved = owner.view.metadata.saved.registry().unwrap();
        assert!(matches!(
            owner.library.try_refresh_fields(saved.clone()),
            Err(Admission::StaleQuery)
        ));
        drop(hold);
        wait(|| {
            owner.metadata_save_tick();
            owner.view.fields.actions_current()
        });
        assert!(owner.view.fields.stamp.unwrap().incarnation > old.incarnation);
        let document = owner.view.fields.registry_document.as_ref().unwrap();
        assert!(Arc::ptr_eq(
            document,
            owner.settings_writer.field_mirror.desired.as_ref().unwrap()
        ));
        assert_eq!(
            document.as_ref(),
            settings::serialized_settings(
                &settings::load_settings_owned(&owner.paths, &owner.installation).unwrap()
            )
            .unwrap()
        );
        assert!(
            owner
                .view
                .fields
                .registry
                .as_ref()
                .unwrap()
                .field(FieldId::ARTIST)
                .is_none()
        );
        application.request_close();
        owner.run();
        assert!(owner.view.shutdown_error.is_none());
    }
    #[test]
    fn field_integration_failed_mirror_retains_saved_document_without_new_authority() {
        let sandbox = Sandbox::new("field-integration-failed-mirror");
        let mut owner = super::super::tests::owner(&sandbox);
        let application = app(&owner);
        wait(|| {
            owner.metadata_save_tick();
            owner.view.fields.actions_current()
        });
        let baseline = owner.view.metadata.saved.registry().unwrap();
        let mut draft = baseline.clone();
        draft.fields[1].name = "Saved renamed Artist".into();
        owner.library.fail_next_field_mirror();
        let intent_proof = owner.view.fields.action_proof().unwrap();
        application
            .try_save_fields_with_proof(draft, baseline, 902, intent_proof)
            .unwrap();
        wait(|| {
            owner.metadata_save_tick();
            owner.view.fields.phase == FieldApplyPhase::Unavailable
        });
        assert_eq!(
            owner.view.metadata.saved.registry().unwrap().fields[1].name,
            "Saved renamed Artist"
        );
        assert!(owner.view.fields.stamp.is_none());
        assert!(owner.view.fields.registry_document.is_none());
        assert!(owner.view.fields.message.contains("did not commit"));
        let actual = settings::load_settings_owned(&owner.paths, &owner.installation).unwrap();
        assert_eq!(actual.metadata, owner.view.metadata.saved.as_ref().clone());
        application.request_close();
        owner.run();
        assert!(owner.view.shutdown_error.is_none());
    }
    #[test]
    fn field_integration_pending_mirror_rejects_new_edit_and_held_proof() {
        let sandbox = Sandbox::new("field-integration-pending-proof");
        let mut owner = super::super::tests::owner(&sandbox);
        let application = app(&owner);
        wait(|| {
            owner.metadata_save_tick();
            owner.view.fields.actions_current()
        });
        // This proof belongs to the actual first edit intent, before insertion.
        let first_proof = owner.view.fields.action_proof().unwrap();
        let baseline = owner.view.metadata.saved.registry().unwrap();
        let mut first = baseline.clone();
        first.fields[1].name = "First saved Artist".into();
        let gate = owner.library.field_mirror_gate();
        let hold = gate.arm();
        application
            .try_save_fields_with_proof(first, baseline, 903, first_proof)
            .unwrap();
        wait(|| {
            owner.metadata_save_tick();
            owner.view.metadata.save_request == 903 && !owner.view.metadata.save_pending
        });
        assert!(owner.view.metadata.save_durable);
        wait(|| {
            owner.metadata_save_tick();
            gate.reached.load(Ordering::Acquire)
        });
        assert!(owner.view.fields.stamp.is_none());
        assert!(!owner.view.fields.actions_current());
        assert!(owner.view.fields.action_proof().is_none());
        let baseline = owner.view.metadata.saved.registry().unwrap();
        let mut held_edit = baseline.clone();
        held_edit.fields[1].name = "Held pending Artist".into();
        let durable_first = std::fs::read(owner.paths.settings_path()).unwrap();
        // A cursor/baseline or an old proof cannot authorize this fresh edit.
        assert_eq!(
            application.try_save_fields(held_edit.clone(), baseline.clone(), 904),
            Err(CommandAdmission::Superseded)
        );
        assert_eq!(
            application.try_save_fields_with_proof(
                held_edit.clone(),
                baseline.clone(),
                904,
                first_proof
            ),
            Err(CommandAdmission::Superseded)
        );
        assert!(!owner.shared.metadata_save.lock().unwrap().reserved);
        assert_eq!(owner.view.metadata.save_request, 903);
        assert_eq!(
            std::fs::read(owner.paths.settings_path()).unwrap(),
            durable_first
        );
        drop(hold);
        wait(|| {
            owner.metadata_save_tick();
            assert_ne!(owner.view.fields.phase, FieldApplyPhase::Unavailable);
            owner.view.fields.actions_current()
        });
        assert_eq!(
            owner.view.fields.registry.as_ref().unwrap().fields[1].name,
            "First saved Artist"
        );
        assert!(Arc::ptr_eq(
            owner.view.fields.registry_document.as_ref().unwrap(),
            owner.settings_writer.field_mirror.desired.as_ref().unwrap()
        ));
        // The same held 904 intent remains stale even after synchronization.
        // Never replace its retained proof with the latest proof at dispatch.
        assert_eq!(
            application.try_save_fields_with_proof(held_edit, baseline, 904, first_proof),
            Err(CommandAdmission::Superseded)
        );
        assert!(!owner.shared.metadata_save.lock().unwrap().reserved);
        assert_eq!(owner.view.metadata.save_request, 903);
        assert_eq!(
            std::fs::read(owner.paths.settings_path()).unwrap(),
            durable_first
        );
        // A separate new edit intent is created only after the real exact ACK.
        let new_proof = owner.view.fields.action_proof().unwrap();
        assert_ne!(new_proof, first_proof);
        let new_baseline = owner.view.metadata.saved.registry().unwrap();
        let mut new_edit = new_baseline.clone();
        new_edit.fields[1].name = "Latest saved Artist".into();
        application
            .try_save_fields_with_proof(new_edit, new_baseline, 905, new_proof)
            .unwrap();
        wait(|| {
            owner.metadata_save_tick();
            owner.view.metadata.save_request == 905
                && !owner.view.metadata.save_pending
                && owner.view.fields.actions_current()
        });
        assert!(owner.view.metadata.save_durable);
        assert_eq!(
            owner.view.fields.registry.as_ref().unwrap().fields[1].name,
            "Latest saved Artist"
        );
        assert!(Arc::ptr_eq(
            owner.view.fields.registry_document.as_ref().unwrap(),
            owner.settings_writer.field_mirror.desired.as_ref().unwrap()
        ));
        assert_eq!(
            owner
                .view
                .fields
                .registry_document
                .as_ref()
                .unwrap()
                .as_ref(),
            settings::serialized_settings(
                &settings::load_settings_owned(&owner.paths, &owner.installation).unwrap()
            )
            .unwrap()
        );
        application.request_close();
        owner.run();
        assert!(owner.view.shutdown_error.is_none());
    }
}

#[cfg(test)]
#[path = "../../dev/tests/group_integration_router.rs"]
mod group_integration_tests;

impl Owner {
    pub(super) fn fields_frontend(&self) -> bool {
        self.settings_writer.field_mirror.frontend
    }
    pub(super) fn remember_field_page(&mut self, page: &crate::page::FieldPage) {
        let stamp = page.stamp();
        if self.view.fields.stamp != Some(stamp.registry)
            || stamp.database_revision != self.library.database_generation()
        {
            return;
        }
        let seen = &mut self.settings_writer.field_mirror.seen;
        if seen.as_ref().is_none_or(|(s, _)| *s != stamp) {
            *seen = Some((stamp, std::collections::VecDeque::with_capacity(384)));
        }
        let (_, ids) = seen.as_mut().unwrap();
        for row in page.rows() {
            if !ids.contains(&row.id()) {
                if ids.len() == 384 {
                    ids.pop_front();
                }
                ids.push_back(row.id());
            }
        }
    }
    pub(super) fn field_row_current(
        &self,
        track: crate::query::TrackId,
        stamp: crate::library_fields::projection::ProjectionStamp,
    ) -> bool {
        self.view.fields.actions_current()
            && self.view.fields.stamp == Some(stamp.registry)
            && stamp.database_revision == self.library.database_generation()
            && self
                .settings_writer
                .field_mirror
                .seen
                .as_ref()
                .is_some_and(|(s, ids)| *s == stamp && ids.contains(&track))
    }
}

#[cfg(test)]
mod stage1_tests {
    use super::*;
    #[test]
    fn settings_library_stage1_lost_mirror_reply_reads_back_original_candidate() {
        let sandbox = crate::test_support::Sandbox::new("stage1-lost-mirror");
        let mut owner = super::super::tests::owner(&sandbox);
        let start = std::time::Instant::now();
        owner.library.lose_next_field_mirror_reply();
        while !owner.view.fields.ready() {
            owner.metadata_save_tick();
            assert!(start.elapsed() < Duration::from_secs(15));
            thread::yield_now();
        }
        assert_eq!(
            owner.view.fields.registry.as_ref().unwrap().as_ref(),
            &FieldRegistry::default()
        );
        owner.shared.closing.store(true, Ordering::Release);
        owner.run();
        assert!(owner.view.shutdown_error.is_none());
    }
}

#[cfg(test)]
mod mirror_m1_tests {
    use super::super::collection_router::CollectionClient;
    use super::*;
    use crate::worker::collections::{self as w, selection};
    fn wait(mut f: impl FnMut() -> bool) {
        let start = std::time::Instant::now();
        while !f() {
            assert!(start.elapsed() < Duration::from_secs(15));
            thread::yield_now();
        }
    }
    fn app(owner: &Owner) -> Application {
        Application {
            shared: owner.shared.clone(),
            owner: std::sync::Mutex::new((None, false)),
        }
    }
    fn fresh() -> w::Request {
        w::Request::Selection(selection::Request::OpenScope {
            source: selection::Source::Songs(
                crate::query::Query::for_field(
                    "",
                    FieldId::TITLE,
                    crate::query::Direction::Ascending,
                )
                .unwrap(),
            ),
            query_epoch: 1,
            display_epoch: 1,
        })
    }
    fn durable(owner: &mut Owner, volume: u8) {
        let mut s = settings::load_settings_owned(&owner.paths, &owner.installation).unwrap();
        s.volume_percent = volume;
        settings::save_settings_owned(&owner.paths, &s, &owner.installation).unwrap();
        owner.fields_saved(s);
    }
    fn ready(owner: &mut Owner) {
        wait(|| {
            owner.metadata_save_tick();
            owner.view.fields.actions_current()
        });
    }
    fn close(mut owner: Owner) {
        app(&owner).request_close();
        owner.run();
        assert!(owner.view.shutdown_error.is_none());
    }
    #[test]
    fn mirror_m1_repeat_durable_save_keeps_registry_identity_until_exact_ack() {
        let sandbox = crate::test_support::Sandbox::new("mirror-m1-repeat");
        let mut owner = super::super::tests::owner(&sandbox);
        let application = app(&owner);
        ready(&mut owner);
        let old = owner.view.fields.clone();
        let gate = owner.library.field_mirror_gate();
        let hold = gate.arm();
        let mut draft = settings::load_settings_owned(&owner.paths, &owner.installation)
            .unwrap()
            .playback;
        draft.repeat_mode = settings::RepeatMode::One;
        owner
            .start_playback_preferences_save(1701, draft.revision, draft)
            .unwrap();
        wait(|| {
            owner.metadata_save_tick();
            owner.take_playback_preferences_save_result().is_some()
        });
        wait(|| {
            owner.metadata_save_tick();
            gate.reached.load(Ordering::Acquire)
        });
        assert!(owner.view.fields.semantic_ready());
        assert!(!owner.view.fields.actions_current());
        assert_eq!(old.stamp, owner.view.fields.stamp);
        assert!(Arc::ptr_eq(
            old.registry.as_ref().unwrap(),
            owner.view.fields.registry.as_ref().unwrap()
        ));
        assert!(Arc::ptr_eq(
            old.registry_document.as_ref().unwrap(),
            owner.view.fields.registry_document.as_ref().unwrap()
        ));
        assert!(matches!(
            application.try_field_collection_request(
                CollectionClient::Table,
                1,
                fresh(),
                old.action_proof().unwrap()
            ),
            Err((CommandAdmission::Superseded, _))
        ));
        assert!(matches!(
            application.try_collection_request(CollectionClient::Table, 1, fresh()),
            Err((CommandAdmission::Superseded, _))
        ));
        drop(hold);
        ready(&mut owner);
        assert_eq!(old.stamp, owner.view.fields.stamp);
        assert!(Arc::ptr_eq(
            old.registry.as_ref().unwrap(),
            owner.view.fields.registry.as_ref().unwrap()
        ));
        assert!(!Arc::ptr_eq(
            old.registry_document.as_ref().unwrap(),
            owner.view.fields.registry_document.as_ref().unwrap()
        ));
        assert_ne!(old.action_proof(), owner.view.fields.action_proof());
        close(owner);
    }
    #[test]
    fn mirror_m1_mailbox_insertion_before_close_is_original_after_close_is_stale() {
        let sandbox = crate::test_support::Sandbox::new("mirror-m1-mailbox-cut");
        let mut owner = super::super::tests::owner(&sandbox);
        ready(&mut owner);
        let application = app(&owner);
        let proof = owner.view.fields.action_proof().unwrap();
        let barrier = Arc::new(std::sync::Barrier::new(2));
        let b = barrier.clone();
        let caller = app(&owner);
        let thread = thread::spawn(move || {
            let result =
                caller.try_field_collection_request(CollectionClient::Table, 1, fresh(), proof);
            b.wait();
            (result, caller)
        });
        barrier.wait();
        let (result, _caller) = thread.join().unwrap();
        assert!(result.is_ok());
        durable(&mut owner, 71);
        assert!(matches!(
            application.try_field_collection_request(CollectionClient::Display, 1, fresh(), proof),
            Err((CommandAdmission::Superseded, _))
        ));
        // The already enqueued request must progress without rechecking old proof.
        wait(|| {
            owner.collection_tick();
            application
                .take_collection_completion()
                .is_some_and(|c| c.local_ticket == 1 && c.result.is_ok())
        });
        ready(&mut owner);
        close(owner);
    }
    #[test]
    fn mirror_m1_coalesced_save_lost_ack_never_replays_original_or_opens_stale_gate() {
        let sandbox = crate::test_support::Sandbox::new("mirror-m1-coalesced");
        let mut owner = super::super::tests::owner(&sandbox);
        ready(&mut owner);
        let old = owner.view.fields.clone();
        let gate = owner.library.field_mirror_gate();
        let hold = gate.arm();
        owner.library.lose_next_field_mirror_reply();
        durable(&mut owner, 70);
        owner.fields_tick();
        wait(|| gate.reached.load(Ordering::Acquire));
        durable(&mut owner, 71);
        drop(hold);
        wait(|| {
            owner.fields_tick();
            assert_eq!(old.stamp, owner.view.fields.stamp);
            if owner.view.fields.actions_current() {
                assert_eq!(
                    owner.view.fields.registry_document.as_deref(),
                    owner.settings_writer.field_mirror.desired.as_deref()
                );
                true
            } else {
                false
            }
        });
        assert_eq!(
            settings::load_settings_owned(&owner.paths, &owner.installation)
                .unwrap()
                .volume_percent,
            71
        );
        close(owner);
    }
    #[test]
    fn mirror_m1_superseded_success_ack_records_original_b_without_opening_c() {
        let sandbox = crate::test_support::Sandbox::new("mirror-m1-stale-success");
        let mut owner = super::super::tests::owner(&sandbox);
        ready(&mut owner);
        let stamp = owner.view.fields.stamp;
        durable(&mut owner, 70);
        owner.fields_tick();
        let mut original = None;
        wait(|| {
            original = owner
                .settings_writer
                .field_mirror
                .pending
                .as_mut()
                .unwrap()
                .ticket
                .as_mut()
                .unwrap()
                .try_outcome();
            original.is_some()
        });
        let pending = owner.settings_writer.field_mirror.pending.take().unwrap();
        durable(&mut owner, 71);
        let Ok(MirrorOutcome::ExactCandidate(ack)) = original.unwrap() else {
            panic!("B did not commit")
        };
        owner.fields_acknowledged(pending, ack);
        assert_eq!(stamp, owner.view.fields.stamp);
        assert!(!owner.view.fields.actions_current());
        assert_ne!(
            owner.view.fields.registry_document.as_deref(),
            owner.settings_writer.field_mirror.desired.as_deref()
        );
        ready(&mut owner);
        close(owner);
    }
    #[test]
    fn mirror_m1_field_group_cursor_cannot_bypass_pending_document_gate() {
        let sandbox = crate::test_support::Sandbox::new("mirror-m1-catalog-cursor");
        let mut owner = super::super::tests::owner(&sandbox);
        ready(&mut owner);
        let application = app(&owner);
        let old = owner.view.fields.clone();
        let request = |after| w::Request::FieldGroups {
            field: FieldId::ARTIST,
            registry: old.stamp.unwrap(),
            after,
        };
        let gate = owner.library.field_mirror_gate();
        let hold = gate.arm();
        durable(&mut owner, 72);
        wait(|| {
            owner.fields_tick();
            gate.reached.load(Ordering::Acquire)
        });
        for after in [None, Some(crate::query::GroupId::new(1).unwrap())] {
            assert!(matches!(
                application.try_collection_request(CollectionClient::Catalog, 1, request(after)),
                Err((CommandAdmission::Superseded, _))
            ));
            assert!(matches!(
                application.try_field_collection_request(
                    CollectionClient::Catalog,
                    1,
                    request(after),
                    old.action_proof().unwrap()
                ),
                Err((CommandAdmission::Superseded, _))
            ));
        }
        assert!(owner.view.fields.semantic_ready());
        assert_eq!(owner.view.fields.stamp, old.stamp);
        drop(hold);
        ready(&mut owner);
        application
            .try_field_collection_request(
                CollectionClient::Catalog,
                1,
                request(Some(crate::query::GroupId::new(1).unwrap())),
                owner.view.fields.action_proof().unwrap(),
            )
            .unwrap();
        let mut completion = None;
        wait(|| {
            owner.collection_tick();
            completion = application.take_collection_completion();
            completion.is_some()
        });
        let completion = completion.unwrap();
        assert_eq!(completion.local_ticket, 1);
        // The fixture has no group1. Current gate proof admits the request,
        // while the independent SQL cursor check still rejects this stale ID.
        assert_eq!(
            completion.policy,
            Some(crate::collections::CollectionError::Stale)
        );
        application
            .try_field_collection_request(
                CollectionClient::Catalog,
                2,
                request(None),
                owner.view.fields.action_proof().unwrap(),
            )
            .unwrap();
        let mut first_page = None;
        wait(|| {
            owner.collection_tick();
            first_page = application.take_collection_completion();
            first_page.is_some()
        });
        let first_page = first_page.unwrap();
        assert_eq!(first_page.local_ticket, 2);
        assert!(
            first_page.result.is_ok(),
            "Current first catalog page failed: {first_page:?}"
        );
        close(owner);
    }
    #[test]
    fn mirror_m1_genuine_field_change_retires_semantic_authority() {
        let sandbox = crate::test_support::Sandbox::new("mirror-m1-real-change");
        let mut owner = super::super::tests::owner(&sandbox);
        ready(&mut owner);
        let old = owner.view.fields.clone();
        let mut s = settings::load_settings_owned(&owner.paths, &owner.installation).unwrap();
        let registry = s.metadata.registry().unwrap();
        let mut draft = registry.clone();
        draft.fields[1].name = "Changed Artist".into();
        s.metadata =
            settings::MetadataSettings::from_registry(draft.saved_after(&registry).unwrap())
                .unwrap();
        settings::save_settings_owned(&owner.paths, &s, &owner.installation).unwrap();
        owner.fields_saved(s);
        assert!(!owner.view.fields.semantic_ready());
        assert!(owner.view.fields.stamp.is_none());
        ready(&mut owner);
        assert_ne!(old.stamp, owner.view.fields.stamp);
        close(owner);
    }
}

#[cfg(test)]
mod mirror_m1_uncertainty_tests {
    use super::*;
    #[test]
    fn mirror_m1_blocked_close_preserves_earlier_causes_and_reports_once() {
        let sandbox = crate::test_support::Sandbox::new("mirror-m1-shutdown-causes");
        let mut owner = super::super::tests::owner(&sandbox);
        let started = std::time::Instant::now();
        while !owner.view.fields.actions_current() {
            owner.metadata_save_tick();
            assert!(started.elapsed() < Duration::from_secs(15));
            thread::yield_now();
        }
        let mut candidate = settings::load_settings_owned(&owner.paths, &owner.installation).unwrap();
        candidate.volume_percent = 70;
        settings::save_settings_owned(&owner.paths, &candidate, &owner.installation).unwrap();
        owner.library.lose_next_field_mirror_reply();
        owner.fields_saved(candidate);
        owner.fields_tick();
        while !owner.settings_writer.field_mirror.pending.as_ref().is_some_and(|p| p.readback) {
            owner.fields_tick();
            assert!(started.elapsed() < Duration::from_secs(15));
            thread::yield_now();
        }
        owner.library.fail_next_field_mirror();
        while !owner.field_mirror_unresolved() {
            owner.fields_tick();
            assert!(started.elapsed() < Duration::from_secs(15));
            thread::yield_now();
        }
        let bytes = std::fs::read(owner.paths.settings_path()).unwrap();
        // This short earlier phase is an aggregation control, not a claimed
        // second physical worker failure. The blocked mirror above is real.
        owner.fail_shutdown("Earlier aggregation control", "Generated short cause");
        owner.shared.closing.store(true, Ordering::Release);
        owner.fields_tick();
        let first = owner.view.shutdown_error.clone().unwrap();
        assert!(first.contains("Earlier aggregation control"));
        assert_eq!(first.matches("Field mirror:").count(), 1);
        for _ in 0..8 { owner.fields_tick(); }
        assert_eq!(owner.view.shutdown_error.as_ref(), Some(&first));
        owner.run();
        let terminal = owner.view.shutdown_error.as_ref().unwrap();
        assert!(terminal.contains("Earlier aggregation control"));
        assert_eq!(terminal.matches("Field mirror:").count(), 1);
        assert!(terminal.contains("final replacement refused"));
        assert_eq!(std::fs::read(owner.paths.settings_path()).unwrap(), bytes);
    }
    #[test]
    fn mirror_m1_unavailable_original_readback_keeps_a_b_c_and_refuses_close_replacement() {
        let sandbox = crate::test_support::Sandbox::new("mirror-m1-readback-unavailable");
        let mut owner = super::super::tests::owner(&sandbox);
        let start = std::time::Instant::now();
        while !owner.view.fields.actions_current() {
            owner.metadata_save_tick();
            assert!(start.elapsed() < Duration::from_secs(15));
            thread::yield_now();
        }
        let old = owner.view.fields.clone();
        let mut b = settings::load_settings_owned(&owner.paths, &owner.installation).unwrap();
        b.volume_percent = 70;
        settings::save_settings_owned(&owner.paths, &b, &owner.installation).unwrap();
        owner.library.lose_next_field_mirror_reply();
        owner.fields_saved(b);
        owner.fields_tick();
        while !owner
            .settings_writer
            .field_mirror
            .pending
            .as_ref()
            .is_some_and(|p| p.readback)
        {
            owner.fields_tick();
            assert!(start.elapsed() < Duration::from_secs(15));
            thread::yield_now();
        }
        owner.library.fail_next_field_mirror();
        while !owner.settings_writer.field_mirror.blocked {
            owner.fields_tick();
            assert!(start.elapsed() < Duration::from_secs(15));
            thread::yield_now();
        }
        assert!(owner.settings_writer.field_mirror.unresolved.is_some());
        let mut c = settings::load_settings_owned(&owner.paths, &owner.installation).unwrap();
        c.volume_percent = 71;
        settings::save_settings_owned(&owner.paths, &c, &owner.installation).unwrap();
        owner.fields_saved(c);
        let bytes = std::fs::read(owner.paths.settings_path()).unwrap();
        owner.fields_tick();
        assert!(!owner.view.fields.actions_current());
        assert_eq!(old.stamp, owner.view.fields.stamp);
        owner.shared.closing.store(true, Ordering::Release);
        owner.run();
        assert!(owner.view.shutdown_error.is_some());
        assert_eq!(std::fs::read(owner.paths.settings_path()).unwrap(), bytes);
    }
}
