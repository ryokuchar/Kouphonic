//! Profile-operation/save orchestration. No compiler/render ACK is fabricated.
use super::*;
use crate::eq_contract as c;
// Pin the already observed original-worker reservation; an inherited
// RUST_MIN_STACK must not turn a bounded EQ/settings owner into another budget.
pub(super) const I_THREAD_STACK_RESERVATION: usize = 2 * 1024 * 1024;
#[path = "eq/compiler.rs"]
mod compiler;
#[path = "eq/gain_status.rs"]
mod gain_status;
#[path = "eq/playback_notification.rs"]
mod playback_notification;
pub use gain_status::{EqGainFacts, EqGainProjection, EqGainSnapshot, EqHeaderGainStatus};
pub use playback_notification::PlaybackInterruptionNotice;
pub(crate) use playback_notification::completed_tuple_change_notice;
#[path = "eq/projection.rs"]
mod projection;
pub(crate) use compiler::{
    EQ_COMPILER_WORK_BYTES, EqBridgeResourceAdmission, EqCompileContext, EqDispatchStatus,
    EqOutputRetirementAck, EqOutputRetirementProof, EqSegmentRole, EqSessionResourceAdmission,
};
pub use projection::{
    EqCoefficientCursor, EqCoefficientFailure, EqCoefficientGeometry, EqCoefficientProjection,
    EqCoefficientSnapshot, EqCoefficientUpdate,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EqOperationPhase {
    Queued,
    Saving,
    Saved,
    NoChange,
    Rejected,
    Uncertain,
    Interrupted,
    Superseded,
}
impl EqOperationPhase {
    fn terminal(self) -> bool {
        matches!(
            self,
            Self::Saved | Self::NoChange | Self::Rejected | Self::Interrupted | Self::Superseded
        )
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EqOperationStatus {
    pub token: c::OperationToken,
    pub base_revision: c::DocumentRevision,
    pub document_revision: Option<c::DocumentRevision>,
    pub phase: EqOperationPhase,
    pub failure: Option<c::SaveFailure>,
    pub message: Arc<str>,
    pub dsp_state: Option<c::DspState>,
    /// Compiler/render references still own this reservation after durable Save.
    pub owners_pending: bool,
}
#[derive(Clone, Debug)]
pub struct EqPresentation {
    #[cfg(feature = "application-integration-controls")]
    pub admitted_intent: Option<c::ProcessingIntent>,
    pub saved: Arc<c::EqDocument>,
    /// Includes accepted active/unsent candidates; never a durable-save claim.
    pub desired: Arc<c::EqDocument>,
    /// Only a future verified render receipt can populate this. Saving cannot.
    pub applied: Option<Arc<c::AppliedProfileSnapshot>>,
    pub dsp: Option<Arc<c::DspReply>>,
    /// Exact transaction content observation; Saved/Prepared never populate it.
    pub processing_applied: Option<c::ProcessingWriteObservation>,
    /// Effective immutable key paired with the same successful content receipt.
    /// Supplies rate/precision and exact source version to the off-render graph.
    pub processing_applied_key: Option<Arc<c::DspKey>>,
    pub processing_operation: Option<c::ProcessingOperationObservation>,
    pub filter_infeasibility: Option<c::FilterInfeasibilityReason>,
    /// Saved live refusal and new-start eligibility; independent of Applied.
    pub deferred: Option<c::DeferredEqStatus>,
    pub apply_target: Option<EqApplyTarget>,
    pub applying_revision: Option<c::DocumentRevision>,
    pub coefficients: EqCoefficientProjection,
    pub gains: EqGainProjection,
    pub output: EqOutputPresentation,
    pub operations: [Option<EqOperationStatus>; c::MAX_OUTSTANDING_OPERATIONS],
    pub latest_token: Option<c::OperationToken>,
    pub save_message: c::EqNotice,
    pub audio_message: c::EqNotice,
    pub compiler_failure: Option<c::CompilerOwnerFailure>,
}
impl Default for EqPresentation {
    fn default() -> Self {
        Self::new(c::EqDocument::default())
    }
}
impl EqPresentation {
    pub(super) fn new(document: c::EqDocument) -> Self {
        let saved = Arc::new(document);
        Self {
            #[cfg(feature = "application-integration-controls")]
            admitted_intent: None,
            desired: saved.clone(),
            saved,
            applied: None,
            dsp: None,
            processing_applied: None,
            processing_applied_key: None,
            processing_operation: None,
            filter_infeasibility: None,
            deferred: None,
            apply_target: None,
            applying_revision: None,
            coefficients: Default::default(),
            gains: Default::default(),
            output: Default::default(),
            operations: Default::default(),
            latest_token: None,
            save_message: c::EqNotice::profiles_loaded("Profiles loaded; no save requested."),
            audio_message: c::EqNotice::no_applied_receipt(
                "No native EQ Applied receipt has been acknowledged.",
            ),
            compiler_failure: None,
        }
    }
}
/// Output preference, lane publication and actual native acceptance are separate.
#[derive(Clone, Debug)]
pub struct EqOutputPresentation {
    pub desired_volume_sequence: u64,
    pub prepared_revision: Option<std::num::NonZeroU64>,
    pub submitted_revision: Option<std::num::NonZeroU64>,
    pub accepted: Option<crate::playback::typed_transport::dsp::OutputReceipt>,
    pub accepted_master: Option<(c::ContentWriteSpan, c::MasterIncarnation)>,
    pub message: Arc<str>,
}
impl Default for EqOutputPresentation {
    fn default() -> Self {
        Self {
            desired_volume_sequence: 0,
            prepared_revision: None,
            submitted_revision: None,
            accepted: None,
            accepted_master: None,
            message: "Output ramp publication awaits qualified output admission.".into(),
        }
    }
}
struct Slot {
    operation: Option<c::ProcessingDocumentOperation>,
    status: EqOperationStatus,
    retry_readback: bool,
    pipeline_owner: PipelineOwner,
    ui_observed: bool,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum PipelineOwner {
    None,
    Compiler,
    #[allow(dead_code)] // Reserved for R's actual descriptor ownership handoff.
    Render,
}
#[derive(Default)]
pub(super) struct Mailbox {
    slots: [Option<Slot>; c::MAX_OUTSTANDING_OPERATIONS],
    latest_token: u64,
    latest_feedback: u64,
    uncertain: bool,
    #[cfg(test)]
    pub(super) settings_os_rejection: Option<(c::OperationToken, i32)>,
}
impl Mailbox {
    pub(super) fn save_pending(&self) -> bool {
        self.uncertain || self.slots.iter().flatten().any(|slot| {
            matches!(slot.status.phase, EqOperationPhase::Queued | EqOperationPhase::Saving)
        })
    }
}
struct ActiveSave {
    token: c::OperationToken,
    candidate: c::EqDocument,
    structural: bool,
}
#[derive(Default)]
pub(super) struct Runtime {
    active: Option<ActiveSave>,
    buffer: settings::eq::EqWriteBuffer,
    compiler: compiler::CompilerRuntime,
}

impl Application {
    pub fn try_apply_eq(&self, target: EqApplyTarget) -> Result<(), CommandAdmission> {
        self.admit_command(Command::ApplyEq(target), true).map(|_| ())
    }

    /// One reservation follows this operation through queue, writer and reply.
    /// Results retain their reservation until explicitly taken. No transport
    /// command/generation is changed and no durable save is claimed at admission.
    pub fn try_eq_action(
        &self,
        action: c::ProfileAction,
        expected: c::DocumentRevision,
    ) -> Result<c::OperationToken, CommandAdmission> {
        self.try_processing_document_action(c::ProcessingDocumentAction::Profile(action), expected)
    }
    /// Complete-document processing edit; one original aggregate reservation and
    /// the existing sole durable writer serve profile and bypass operations.
    pub fn try_processing_document_action(
        &self,
        action: c::ProcessingDocumentAction,
        expected: c::DocumentRevision,
    ) -> Result<c::OperationToken, CommandAdmission> {
        if let c::ProcessingDocumentAction::Profile(c::ProfileAction::SetPoint {
            field,
            value,
            ..
        }) = &action
        {
            let valid = match field {
                c::PointField::Frequency => c::FrequencyHz::new(*value).map(|_| ()),
                c::PointField::Gain => c::PointGainDb::new(*value).map(|_| ()),
                c::PointField::Q => c::QualityFactor::new(*value).map(|_| ()),
            };
            valid.map_err(|_| CommandAdmission::Invalid)?;
        }
        // Lock order is commands -> EQ. Reserve both without waiting before any
        // token/retry mutation; the accepted wake cannot fail after mutation.
        let queue = self
            .shared
            .commands
            .try_lock()
            .map_err(|_| CommandAdmission::Busy)?;
        let mut mailbox = self
            .shared
            .eq
            .try_lock()
            .map_err(|_| CommandAdmission::Busy)?;
        if self.shared.closing.load(Ordering::Acquire) {
            return Err(CommandAdmission::Closed);
        }
        if mailbox.uncertain {
            return Err(CommandAdmission::Busy);
        }
        let index = mailbox
            .slots
            .iter()
            .position(Option::is_none)
            .ok_or(CommandAdmission::Full)?;
        let next = mailbox
            .latest_token
            .checked_add(1)
            .ok_or(CommandAdmission::Closed)?;
        let token = c::OperationToken::new(next).map_err(|_| CommandAdmission::Closed)?;
        mailbox.slots[index] = Some(Slot {
            operation: Some(c::ProcessingDocumentOperation {
                token,
                base_document_revision: expected,
                action,
            }),
            status: EqOperationStatus {
                token,
                base_revision: expected,
                document_revision: None,
                phase: EqOperationPhase::Queued,
                failure: None,
                message: "Profile operation queued; waiting for durable storage.".into(),
                dsp_state: None,
                owners_pending: false,
            },
            retry_readback: false,
            pipeline_owner: PipelineOwner::None,
            ui_observed: false,
        });
        self.shared.eq_live_fence.invalidate();
        mailbox.latest_token = next;
        mailbox.latest_feedback = next;
        #[cfg(test)]
        self.shared.eq_probe_epoch.fetch_add(1, Ordering::AcqRel);
        drop(mailbox);
        self.shared.signal_work_locked(&queue);
        Ok(token)
    }
    /// Consumes a terminal save-operation result, not an Applied DSP receipt.
    /// Uncertain keeps the original reservation for explicit same-token readback.
    pub fn try_take_eq_result(
        &self,
        token: c::OperationToken,
    ) -> Result<Option<EqOperationStatus>, CommandAdmission> {
        let mut mailbox = self
            .shared
            .eq
            .try_lock()
            .map_err(|_| CommandAdmission::Busy)?;
        let index = mailbox
            .slots
            .iter()
            .position(|s| s.as_ref().is_some_and(|s| s.status.token == token))
            .ok_or(CommandAdmission::Invalid)?;
        if !mailbox.slots[index]
            .as_ref()
            .unwrap()
            .status
            .phase
            .terminal()
        {
            return Ok(None);
        }
        let slot = mailbox.slots[index].as_mut().unwrap();
        if slot.ui_observed {
            return Ok(None);
        }
        slot.ui_observed = true;
        let result = slot.status.clone();
        if slot.pipeline_owner == PipelineOwner::None {
            mailbox.slots[index].take();
        }
        Ok(Some(result))
    }
    pub fn try_retry_eq_readback(&self, token: c::OperationToken) -> Result<(), CommandAdmission> {
        // Lock order is commands -> EQ. Reserve both without waiting before any
        // token/retry mutation; the accepted wake cannot fail after mutation.
        let queue = self
            .shared
            .commands
            .try_lock()
            .map_err(|_| CommandAdmission::Busy)?;
        let mut mailbox = self
            .shared
            .eq
            .try_lock()
            .map_err(|_| CommandAdmission::Busy)?;
        if self.shared.closing.load(Ordering::Acquire) {
            return Err(CommandAdmission::Closed);
        }
        let slot = mailbox
            .slots
            .iter_mut()
            .flatten()
            .find(|s| s.status.token == token)
            .ok_or(CommandAdmission::Invalid)?;
        if slot.status.phase != EqOperationPhase::Uncertain {
            return Err(CommandAdmission::Invalid);
        }
        self.shared.eq_live_fence.invalidate();
        slot.retry_readback = true;
        #[cfg(test)]
        self.shared.eq_probe_epoch.fetch_add(1, Ordering::AcqRel);
        drop(mailbox);
        self.shared.signal_work_locked(&queue);
        Ok(())
    }
}

pub(super) fn interrupt_unstarted(shared: &Shared) {
    let mut mailbox = shared.eq.lock().unwrap_or_else(|e| e.into_inner());
    for slot in mailbox.slots.iter_mut().flatten() {
        if slot.status.phase == EqOperationPhase::Queued {
            slot.operation = None;
            slot.status.phase = EqOperationPhase::Interrupted;
            slot.status.message =
                "Profile operation interrupted before application startup completed.".into();
        }
    }
    let statuses = std::array::from_fn(|i| mailbox.slots[i].as_ref().map(|s| s.status.clone()));
    drop(mailbox);
    shared
        .snapshot
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .eq
        .operations = statuses;
}

impl Owner {
    pub(super) fn initialize_eq_coordinator(&mut self, document: c::EqDocument) -> io::Result<()> {
        self.initialize_eq_settings(document.clone())?;
        self.view.eq = EqPresentation::new(document);
        Ok(())
    }
    fn eq_status(
        &self,
        token: c::OperationToken,
        phase: EqOperationPhase,
        revision: Option<c::DocumentRevision>,
        failure: Option<c::SaveFailure>,
        message: &str,
    ) {
        #[cfg(test)]
        if phase == EqOperationPhase::Saved {
            self.eq_timing_saved_ack(token, revision);
        }
        let mut mailbox = self.shared.eq.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(slot) = mailbox
            .slots
            .iter_mut()
            .flatten()
            .find(|s| s.status.token == token)
        {
            slot.status.phase = phase;
            slot.status.document_revision = revision;
            slot.status.failure = failure;
            slot.status.message = bounded_error(message);
            if phase.terminal() {
                slot.operation = None;
            }
        }
    }
    fn project_eq_operations(&mut self) {
        let mailbox = self.shared.eq.lock().unwrap_or_else(|e| e.into_inner());
        self.view.eq.operations =
            std::array::from_fn(|i| mailbox.slots[i].as_ref().map(|s| s.status.clone()));
        self.view.eq.latest_token = c::OperationToken::new(mailbox.latest_feedback).ok();
        // An old completion cannot replace feedback belonging to a newer intent.
        if let Some(status) = mailbox
            .slots
            .iter()
            .flatten()
            .find(|s| s.status.token.get() == mailbox.latest_feedback)
        {
            self.view.eq.save_message = if status.status.phase == EqOperationPhase::Saved {
                c::EqNotice::profiles_durable(status.status.message.clone())
            } else {
                status.status.message.clone().into()
            };
        }
    }
    fn eq_save_result(&mut self, result: c::SaveResult) {
        let Some(active) = self.eq_runtime.active.as_ref() else {
            return;
        };
        if result.token != active.token || result.document_revision != active.candidate.revision {
            return;
        }
        match result.disposition {
            c::SaveDisposition::Durable => {
                if self.saved_eq_settings() != &active.candidate
                    || active.candidate.revision <= self.view.eq.saved.revision
                {
                    return;
                }
                let previous = self.view.eq.saved.clone();
                self.view.eq.saved = Arc::new(active.candidate.clone());
                if self.eq_runtime.buffer.pending().is_none() {
                    self.view.eq.desired = self.view.eq.saved.clone();
                }
                self.eq_hold_compiler_token(result.token);
                self.eq_status(result.token, EqOperationPhase::Saved, Some(result.document_revision), None,
                    "Profiles saved durably. DSP admission and native Applied status are reported separately.");
                self.eq_runtime.active = None;
                self.shared
                    .eq
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .uncertain = false;
                self.eq_compile_saved(result.token, &previous);
            }
            c::SaveDisposition::Rejected(failure) => {
                self.eq_status(
                    result.token,
                    EqOperationPhase::Rejected,
                    Some(result.document_revision),
                    Some(failure),
                    "Profiles were not saved; previous saved settings and applied audio remain.",
                );
                self.eq_runtime.active = None;
                self.discard_eq_buffer();
                self.shared
                    .eq
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .uncertain = false;
            }
            c::SaveDisposition::Uncertain => {
                self.eq_status(result.token, EqOperationPhase::Uncertain, Some(result.document_revision), None,
                    "Settings outcome is unresolved; existing file preserved. Explicit readback is required.");
                self.shared
                    .eq
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .uncertain = true;
            }
        }
    }
    fn discard_eq_buffer(&mut self) {
        if let Some(pending) = self.eq_runtime.buffer.take() {
            self.eq_status(pending.token, EqOperationPhase::Interrupted, Some(pending.document.revision), None,
                "Unsent profile draft interrupted after an earlier save failure; correct the retained editor draft explicitly.");
        }
        self.view.eq.desired = self.view.eq.saved.clone();
    }
    /// A known committed Audio/local-sync fault holds the shared reservation,
    /// but is not a writer to wait for or storage uncertainty to retry.
    fn eq_retire_unsent_for_audio_sync_fault(&mut self) -> bool {
        if self.settings_write_block_reason()
            != Some(super::settings_writer::SettingsWriteBlock::AudioCommittedButUnsynchronized)
            || self.settings_writer_io_active()
            || self.eq_runtime.active.is_some()
        {
            return false;
        }
        let mut mailbox = self.shared.eq.lock().unwrap_or_else(|e| e.into_inner());
        for slot in mailbox.slots.iter_mut().flatten() {
            if slot.status.phase == EqOperationPhase::Queued {
                slot.operation = None;
                slot.retry_readback = false;
                slot.status.phase = EqOperationPhase::Interrupted;
                slot.status.message = "Unsent profile operation interrupted: Audio settings were saved on disk but local synchronization failed; further settings writes are blocked.".into();
            }
        }
        drop(mailbox);
        self.eq_runtime.buffer.take();
        self.view.eq.desired = self.view.eq.saved.clone();
        self.project_eq_operations();
        true
    }
    pub(super) fn eq_tick(&mut self) {
        self.eq_compiler_tick();
        if let Some(result) = self.take_eq_settings_save_result() {
            self.eq_save_result(result);
        }
        if self.eq_retire_unsent_for_audio_sync_fault() {
            return;
        }
        if let Some((token, revision)) = self
            .eq_runtime
            .active
            .as_ref()
            .map(|a| (a.token, a.candidate.revision))
        {
            let retry = {
                let mut mailbox = self.shared.eq.lock().unwrap_or_else(|e| e.into_inner());
                mailbox
                    .slots
                    .iter_mut()
                    .flatten()
                    .find(|s| s.status.token == token)
                    .is_some_and(|s| std::mem::take(&mut s.retry_readback))
            };
            if retry {
                match self.retry_uncertain_eq_readback() {
                    Ok(()) => self.eq_status(token, EqOperationPhase::Saving, Some(revision), None,
                        "Reading back the same unresolved settings document; no replacement is retried."),
                    Err(error) => self.eq_status(token, EqOperationPhase::Uncertain, Some(revision), None,
                        &format!("Readback was not admitted: {error}")),
                }
            }
        }
        if self.settings_outcome_uncertain() {
            self.shared
                .eq
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .uncertain = true;
            self.project_eq_operations();
            return;
        }
        // Stage in token order. Structural actions wait for all earlier saves;
        // only ordinary unsent edits can be coalesced by S's one-document buffer.
        for _ in 0..c::MAX_OUTSTANDING_OPERATIONS {
            let (operation, reservations) = {
                let mailbox = self.shared.eq.lock().unwrap_or_else(|e| e.into_inner());
                let operation = mailbox
                    .slots
                    .iter()
                    .flatten()
                    .filter_map(|s| s.operation.as_ref())
                    .min_by_key(|op| op.token)
                    .cloned();
                let Some(operation) = operation else { break };
                (
                    operation,
                    mailbox
                        .slots
                        .iter()
                        .flatten()
                        .map(|s| s.status.token)
                        .collect::<Vec<_>>(),
                )
            };
            let active = self.eq_runtime.active.as_ref().map(|a| a.structural);
            let pending_structural = self
                .eq_runtime
                .buffer
                .pending()
                .is_some_and(|p| p.structural);
            if active == Some(true)
                || pending_structural
                || (matches!(&operation.action, c::ProcessingDocumentAction::Profile(action) if settings::eq::is_structural(action))
                    && (active.is_some() || self.eq_runtime.buffer.pending().is_some()))
            {
                break;
            }
            if operation.base_document_revision != self.view.eq.desired.revision {
                self.eq_status(operation.token, EqOperationPhase::Rejected, None, Some(c::SaveFailure::StaleRevision),
                    "Saved profiles changed; reload the current revision before committing this draft.");
            } else {
                match self.eq_runtime.buffer.stage_document(
                    &self.view.eq.desired,
                    &operation,
                    &reservations,
                    active,
                ) {
                    Ok((false, _)) => {
                        self.eq_status(
                            operation.token,
                            EqOperationPhase::NoChange,
                            Some(self.view.eq.desired.revision),
                            None,
                            "No profile change; no save or audio revision was created.",
                        );
                    }
                    Ok((true, superseded)) => {
                        #[cfg(test)]
                        self.eq_timing_at(
                            "coordinator_accept",
                            operation.token,
                            std::time::Instant::now(),
                        );
                        if let Some(token) = superseded {
                            self.eq_status(token, EqOperationPhase::Superseded, None, None,
                                "A newer unsent edit includes this change; this operation was superseded.");
                        }
                        self.view.eq.desired =
                            Arc::new(self.eq_runtime.buffer.pending().unwrap().document.clone());
                        let mut mailbox = self.shared.eq.lock().unwrap_or_else(|e| e.into_inner());
                        if let Some(slot) = mailbox
                            .slots
                            .iter_mut()
                            .flatten()
                            .find(|s| s.status.token == operation.token)
                        {
                            slot.operation = None;
                            slot.status.document_revision = Some(self.view.eq.desired.revision);
                        }
                    }
                    Err(error) => self.eq_status(
                        operation.token,
                        EqOperationPhase::Rejected,
                        None,
                        Some(c::SaveFailure::Invalid),
                        &format!("Profile operation rejected: {error}"),
                    ),
                }
            }
        }
        let writer_reserved = self
            .shared
            .metadata_save
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .reserved;
        if self.eq_runtime.active.is_none()
            && !writer_reserved
            && let Some(pending) = self.eq_runtime.buffer.pending().cloned()
        {
            #[cfg(test)]
            self.eq_timing_at("save_submit", pending.token, std::time::Instant::now());
            match self.start_eq_settings_save(pending.token, pending.document.clone()) {
                Ok(()) => {
                    self.eq_runtime.buffer.take();
                    self.eq_status(
                        pending.token,
                        EqOperationPhase::Saving,
                        Some(pending.document.revision),
                        None,
                        "Saving profiles; waiting for durable storage acknowledgment.",
                    );
                    self.eq_runtime.active = Some(ActiveSave {
                        token: pending.token,
                        candidate: pending.document,
                        structural: pending.structural,
                    });
                }
                Err(error) => {
                    let reserved = self
                        .shared
                        .metadata_save
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .reserved;
                    if !reserved {
                        self.eq_status(
                            pending.token,
                            EqOperationPhase::Rejected,
                            None,
                            Some(c::SaveFailure::Storage),
                            &format!("Profile save was not admitted: {error}"),
                        );
                        self.eq_runtime.buffer.take();
                        self.view.eq.desired = self.view.eq.saved.clone();
                    }
                }
            }
        }
        self.project_eq_operations();
    }
    pub(super) fn close_eq_operations(&mut self) {
        self.eq_close_compiler();
        // Close seals new admissions but retires accepted profile operations
        // through their actual writer. An unresolved readback cannot be replaced.
        loop {
            self.metadata_save_tick();
            self.eq_tick();
            if self.eq_retire_unsent_for_audio_sync_fault() {
                break;
            }
            let pending = {
                let mailbox = self.shared.eq.lock().unwrap_or_else(|e| e.into_inner());
                mailbox.slots.iter().flatten().any(|s| {
                    matches!(
                        s.status.phase,
                        EqOperationPhase::Queued | EqOperationPhase::Saving
                    )
                })
            };
            let readback_in_flight = {
                let mailbox = self.shared.eq.lock().unwrap_or_else(|e| e.into_inner());
                mailbox
                    .slots
                    .iter()
                    .flatten()
                    .any(|s| s.status.phase == EqOperationPhase::Saving)
            };
            if self.settings_outcome_uncertain() && !readback_in_flight {
                let mut mailbox = self.shared.eq.lock().unwrap_or_else(|e| e.into_inner());
                for slot in mailbox.slots.iter_mut().flatten() {
                    if slot.status.phase == EqOperationPhase::Queued {
                        slot.operation = None;
                        slot.status.phase = EqOperationPhase::Interrupted;
                        slot.status.message =
                            "Profile operation interrupted by unresolved settings storage.".into();
                    }
                }
                drop(mailbox);
                self.project_eq_operations();
                break;
            }
            if !pending {
                break;
            }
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
        // Report after the complete original writer/readback drain, without
        // replacing earlier shutdown phases or turning a failed join into OK.
        self.eq_report_compiler_shutdown_failure();
    }
}

#[cfg(test)]
#[path = "../../dev/tests/application_eq.rs"]
mod tests;

#[cfg(test)]
pub(crate) use compiler::tests::live_preflight::authenticated_factory::native_case::NativeApplicationCase;

#[cfg(all(test, windows, feature = "original-startup-eq-diagnostics"))]
pub(crate) fn run_gate_a() {
    compiler::gate_a::run();
}
#[cfg(all(test, windows, feature = "original-startup-eq-diagnostics"))]
pub(crate) fn run_gate_b() {
    compiler::gate_a::gate_b::run();
}
#[cfg(all(test, windows, feature = "original-startup-eq-diagnostics"))]
pub(crate) fn run_f32_startup() {
    compiler::gate_a::f32_startup::run();
}

#[cfg(all(test, windows, feature = "original-startup-eq-diagnostics"))]
pub(crate) fn run_integer_startup() {
    compiler::gate_a::integer_startup::run();
}
#[cfg(all(test, windows, feature = "original-startup-eq-diagnostics"))]
pub(crate) fn run_f64_startup() {
    compiler::gate_a::f64_startup::run();
}
