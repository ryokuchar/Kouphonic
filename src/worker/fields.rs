//! Reserved registry installation on the sole SQL owner; no ordinary reply slot.
use super::*;
pub use crate::database::fields::{MirrorOutcome, RegistryAck};
/// Encoded prior A, original B, latest desired C and ACK. Shared Arc witnesses
/// are counted once. Registry clone capacities, descriptors,
/// validation scratch and SQL storage are separately charged by their owners.
pub const MIRROR_RESERVED_BYTES: usize = 4 * crate::settings::MAX_SETTINGS_BYTES;
struct Reservation(Arc<AtomicBool>);
impl Drop for Reservation {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}
pub(super) struct Work {
    _reservation: Arc<Reservation>,
    settings: Box<crate::settings::Settings>,
    readback: bool,
    prior: Option<Arc<[u8]>>,
    reply: Option<SyncSender<Result<MirrorOutcome, LibraryError>>>,
}
impl Work {
    pub(super) fn execute(mut self, db: &Database, control: &Control) -> Result<(), LibraryError> {
        #[cfg(test)]
        control.fields.step_gate.pass();
        #[cfg(test)]
        if control.fields.fail_next.swap(false, Ordering::AcqRel) {
            if let Some(reply) = self.reply.take() {
                let _ = reply.send(Err(io::Error::other(
                    "Injected registry mirror installation failure",
                )
                .into()));
            }
            return Ok(());
        }
        let result = if self.readback {
            db.field_mirror_outcome(&self.settings, self.prior.as_deref())
        } else {
            db.install_field_registry(&self.settings)
                .map(MirrorOutcome::ExactCandidate)
        };
        if matches!(&result, Err(LibraryError::RuntimeCleanup { .. })) {
            return result.map(|_| ());
        }
        if matches!(&result, Ok(MirrorOutcome::ExactCandidate(_))) {
            *control
                .fields_admitted
                .lock()
                .unwrap_or_else(|e| e.into_inner()) =
                Some(Arc::new(self.settings.metadata.registry()?));
        }
        if let Ok(view) = db.maintenance_view() {
            control.imports.publish_maintenance(view);
        }
        #[cfg(test)]
        if !self.readback && control.fields.lose_reply.swap(false, Ordering::AcqRel) {
            drop(self.reply.take());
            return Ok(());
        }
        if let Some(reply) = self.reply.take() {
            let _ = reply.send(result);
        }
        Ok(())
    }
}
impl Drop for Work {
    fn drop(&mut self) {
        if let Some(reply) = self.reply.take() {
            let _ = reply.try_send(Err(LibraryError::Closed));
        }
    }
}
#[derive(Default)]
pub(super) struct Mailbox {
    pending: Mutex<Option<Work>>,
    busy: Arc<AtomicBool>,
    #[cfg(test)]
    step_gate: Arc<crate::playback::device::DeviceTestGate>,
    #[cfg(test)]
    fail_next: AtomicBool,
    #[cfg(test)]
    lose_reply: AtomicBool,
}
impl Mailbox {
    pub(super) fn take(&self) -> Option<Work> {
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
    }
    pub(super) fn close(&self) {
        drop(self.take());
    }
}
/// Retain through exact ACK handling or original worker shutdown. Dropping a
/// ticket never cancels an already started mirror transaction or replays it.
pub struct InstallTicket {
    reply: Receiver<Result<MirrorOutcome, LibraryError>>,
    _reservation: Arc<Reservation>,
    finished: bool,
}
impl InstallTicket {
    pub(crate) fn finished(&self) -> bool {
        self.finished
    }
    pub fn try_complete(&mut self) -> Option<Result<RegistryAck, LibraryError>> {
        self.try_outcome().map(|result| {
            result.and_then(|outcome| match outcome {
                MirrorOutcome::ExactCandidate(ack) => Ok(ack),
                _ => Err(LibraryError::InvalidImport),
            })
        })
    }
    pub(crate) fn try_outcome(&mut self) -> Option<Result<MirrorOutcome, LibraryError>> {
        if self.finished {
            return None;
        }
        let result = match self.reply.try_recv() {
            Ok(reply) => Some(reply),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err(LibraryError::Closed)),
        };
        self.finished = result.is_some();
        result
    }
}

impl LibraryWorker {
    /// Transfer the original one-install reservation into readback. There is
    /// no release/reacquire gap in which a later mirror could invalidate the
    /// ExactPrior noncommit witness. The sole SQL owner orders this after Work.
    pub(crate) fn resolve_field_mirror(
        &self,
        mut ticket: InstallTicket,
        settings: &crate::settings::Settings,
        prior: Option<Arc<[u8]>>,
    ) -> Result<InstallTicket, (Admission, InstallTicket)> {
        if !Arc::ptr_eq(&ticket._reservation.0, &self.control.fields.busy) {
            return Err((Admission::StaleQuery, ticket));
        }
        if !ticket.finished {
            return Err((Admission::QueueFull, ticket));
        }
        let settings = Box::new(settings.clone());
        let (reply, rx) = mpsc::sync_channel(1);
        let mut slot = self
            .control
            .fields
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if self.control.stopping() {
            return Err((Admission::Closed, ticket));
        }
        if slot.is_some() {
            return Err((Admission::QueueFull, ticket));
        }
        *slot = Some(Work {
            _reservation: ticket._reservation.clone(),
            settings,
            readback: true,
            prior,
            reply: Some(reply),
        });
        ticket.reply = rx;
        ticket.finished = false;
        drop(slot);
        self.control.notify();
        Ok(ticket)
    }
    #[cfg(test)]
    pub(crate) fn field_mirror_gate(&self) -> Arc<crate::playback::device::DeviceTestGate> {
        self.control.fields.step_gate.clone()
    }
    #[cfg(test)]
    pub(crate) fn fail_next_field_mirror(&self) {
        self.control.fields.fail_next.store(true, Ordering::Release);
    }
    fn captured_registry(
        &self,
        registry: crate::library_fields::FieldRegistry,
    ) -> Result<crate::library_fields::FieldRegistry, Admission> {
        let registry = registry
            .normalized()
            .map_err(|_| Admission::InvalidOffset)?;
        let admitted = self
            .control
            .fields_admitted
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if admitted.as_ref().is_none_or(|m| {
            m.extraction_revision != registry.extraction_revision || !m.same_extraction(&registry)
        }) {
            return Err(Admission::StaleQuery);
        }
        Ok(registry)
    }
    fn captured_fields(
        &self,
        registry: crate::library_fields::FieldRegistry,
    ) -> Result<crate::import::ReadMapping, Admission> {
        self.captured_registry(registry)
            .map(|registry| crate::import::ReadMapping::Fields(Arc::new(registry)))
    }
    pub fn try_import_with_fields(
        &self,
        path: &std::path::Path,
        registry: crate::library_fields::FieldRegistry,
    ) -> Result<u64, Admission> {
        self.try_import_kind_mapping(path, None, self.captured_fields(registry)?)
    }
    pub fn try_import_source_with_fields(
        &self,
        kind: SourceKind,
        path: &std::path::Path,
        registry: crate::library_fields::FieldRegistry,
    ) -> Result<u64, Admission> {
        self.try_import_kind_mapping(path, Some(kind), self.captured_fields(registry)?)
    }
    pub fn try_refresh_fields(
        &self,
        registry: crate::library_fields::FieldRegistry,
    ) -> Result<u64, Admission> {
        self.try_refresh_read_mapping(self.captured_fields(registry)?)
    }
    pub(crate) fn try_refresh_fields_watching(
        &self,
        registry: crate::library_fields::FieldRegistry,
        track: Option<TrackId>,
    ) -> Result<u64, Admission> {
        self.try_refresh_read_mapping_watching(self.captured_fields(registry)?, track)
    }
    /// Call only with the exact matching durable/readback whole-document candidate.
    /// Save and mirror installation have distinct acknowledgments.
    pub fn try_install_fields(
        &self,
        settings: &crate::settings::Settings,
    ) -> Result<InstallTicket, Admission> {
        self.enqueue_field_install(settings)
    }
    #[cfg(test)]
    pub(crate) fn lose_next_field_mirror_reply(&self) {
        self.control
            .fields
            .lose_reply
            .store(true, Ordering::Release);
    }
    fn enqueue_field_install(
        &self,
        settings: &crate::settings::Settings,
    ) -> Result<InstallTicket, Admission> {
        crate::settings::serialized_settings(settings).map_err(|_| Admission::QueryTooLarge)?;
        let mailbox = &self.control.fields;
        if mailbox
            .busy
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Err(Admission::QueueFull);
        }
        let (reply, rx) = mpsc::sync_channel(1);
        let reservation = Arc::new(Reservation(mailbox.busy.clone()));
        let ticket = InstallTicket {
            reply: rx,
            _reservation: reservation.clone(),
            finished: false,
        };
        let mut slot = mailbox.pending.lock().unwrap_or_else(|e| e.into_inner());
        if self.control.stopping() {
            return Err(Admission::Closed);
        }
        if slot.is_some() {
            return Err(Admission::QueueFull);
        }
        *slot = Some(Work {
            _reservation: reservation,
            settings: Box::new(settings.clone()),
            readback: false,
            prior: None,
            reply: Some(reply),
        });
        drop(slot);
        self.control.notify();
        Ok(ticket)
    }
}

impl LibraryWorker {
    pub fn library_read_view(&self) -> crate::application::library_maintenance::LibraryReadView {
        let mut view = self
            .control
            .imports
            .maintenance
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let progress = self.control.imports.progress();
        view.terminal_failure = self
            .control
            .imports
            .maintenance_failure
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if view.active_id == Some(progress.request_id)
            && progress.metadata_refresh
            && progress.request_id != 0
        {
            view.committed_progress = progress.committed;
        }
        if view.active_id == Some(progress.request_id) {
            view.retired = progress.retired;
            view.committed_progress = progress.committed;
            if progress.retired {
                view.active_id = None;
                view.phase = if progress.status == crate::import::ImportStatus::Completed {
                    crate::application::library_maintenance::LibraryReadPhase::Complete
                } else {
                    crate::application::library_maintenance::LibraryReadPhase::Interrupted
                };
            }
        }
        view
    }
    pub fn try_library_read(
        &self,
        intent: crate::application::library_maintenance::LibraryReadIntent,
        registry: crate::library_fields::FieldRegistry,
        watch: Option<TrackId>,
    ) -> Result<u64, Admission> {
        use crate::application::library_maintenance::LibraryReadIntent;
        if let LibraryReadIntent::Cancel(operation) = intent {
            if !self.control.imports.cancel_maintenance(operation) {
                return Err(Admission::StaleQuery);
            }
            self.control.notify();
            return Ok(operation);
        }
        let mapping_revision = self.captured_registry(registry)?.extraction_revision;
        let terminal = self
            .control
            .terminal
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if terminal.is_some() || self.control.stopping() {
            return Err(Admission::Closed);
        }
        let id = self
            .control
            .imports
            .begin_metadata(mapping_revision, true)?;
        // Establish queued action authority before dispatch can reach SQL.
        let maintenance_before = {
            let mut view = self
                .control
                .imports
                .maintenance
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let before = (
                view.clone(),
                self.control
                    .imports
                    .maintenance_request
                    .load(Ordering::Acquire),
            );
            self.control
                .imports
                .maintenance_request
                .store(id, Ordering::Release);
            view.active_id = Some(id);
            view.retired = false;
            view.phase = crate::application::library_maintenance::LibraryReadPhase::Capturing;
            view.error = None;
            before
        };
        if let Err(error) = self.import_jobs.try_send(ImportJob::Maintenance {
            id,
            intent,
            mapping_revision,
            watch,
        }) {
            *self
                .control
                .imports
                .maintenance
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = maintenance_before.0;
            self.control
                .imports
                .maintenance_request
                .store(maintenance_before.1, Ordering::Release);
            self.control.imports.abandon();
            return Err(match error {
                TrySendError::Full(_) => Admission::ImportBusy,
                TrySendError::Disconnected(_) => Admission::Closed,
            });
        }
        drop(terminal);
        self.control.notify();
        Ok(id)
    }
}
