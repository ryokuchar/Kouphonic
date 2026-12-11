// GPL-3.0-only. UI-owned adapter to the actual I1 coordinator; no I/O or DSP ACKs.
use super::eq_graph::{self, RoundedResponse};
use super::{
    MainWindow,
    eq_binding::Binding,
    eq_editor::{Admission, EditorViewModel},
    notification_root::{CallbackReceipt, resolve_callback, setting_result,
        setting_result_with_action, update_setting_result_state},
    notifications::{Action as NoticeAction, Owner as NoticeOwner, Severity},
};
use kouphonic::{
    application::{
        Application, ApplicationSnapshot, ApplicationState, CommandAdmission, EqCoefficientCursor,
        EqCoefficientGeometry, EqCoefficientSnapshot, EqOperationPhase, EqOperationStatus,
        EqApplyTarget, EqPresentation,
    },
    eq_contract::*,
};
use slint::ComponentHandle;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::{Arc, Weak},
};

struct ResponseCopy {
    geometry: Weak<EqCoefficientGeometry>,
    profile: ProfileId,
    response: RoundedResponse,
}
fn copied_response(
    cache: &RefCell<Option<ResponseCopy>>,
    snapshot: &EqCoefficientSnapshot,
) -> Result<RoundedResponse, eq_graph::GraphError> {
    let mut cache = cache.borrow_mut();
    if !cache
        .as_ref()
        .is_some_and(|old| std::ptr::eq(old.geometry.as_ptr(), Arc::as_ptr(snapshot.geometry())))
    {
        *cache = Some(ResponseCopy {
            geometry: Arc::downgrade(snapshot.geometry()),
            profile: snapshot.profile().id,
            response: RoundedResponse::from_application(snapshot.geometry())?,
        });
    }
    cache.as_mut().unwrap().profile = snapshot.profile().id;
    Ok(cache.as_ref().unwrap().response.clone())
}

/// UI test seam around the real coordinator, not a second save implementation.
trait Owner {
    fn action(
        &self,
        action: ProfileAction,
        revision: DocumentRevision,
    ) -> Result<OperationToken, CommandAdmission>;
    fn take(&self, token: OperationToken) -> Result<Option<EqOperationStatus>, CommandAdmission>;
    fn readback(&self, token: OperationToken) -> Result<(), CommandAdmission>;
    fn supports_processing_documents(&self) -> bool {
        false
    }
    fn document_action(
        &self,
        _action: ProcessingDocumentAction,
        _revision: DocumentRevision,
    ) -> Result<OperationToken, CommandAdmission> {
        Err(CommandAdmission::Invalid)
    }
}
impl Owner for Application {
    fn action(
        &self,
        action: ProfileAction,
        revision: DocumentRevision,
    ) -> Result<OperationToken, CommandAdmission> {
        self.try_eq_action(action, revision)
    }
    fn take(&self, token: OperationToken) -> Result<Option<EqOperationStatus>, CommandAdmission> {
        self.try_take_eq_result(token)
    }
    fn readback(&self, token: OperationToken) -> Result<(), CommandAdmission> {
        self.try_retry_eq_readback(token)
    }
    fn supports_processing_documents(&self) -> bool {
        true
    }
    fn document_action(
        &self,
        action: ProcessingDocumentAction,
        revision: DocumentRevision,
    ) -> Result<OperationToken, CommandAdmission> {
        self.try_processing_document_action(action, revision)
    }
}
#[derive(Clone)]
struct Pending {
    editor_token: OperationToken,
    owner_token: OperationToken,
    terminal: Option<EqOperationStatus>,
}
#[derive(Clone)]
struct PendingProcessing {
    owner_token: OperationToken,
    terminal: Option<EqOperationStatus>,
}
#[derive(Default)]
struct State {
    pending: Option<Pending>,
    processing: Option<PendingProcessing>,
    feedback: Option<String>,
}
#[derive(PartialEq, Eq)]
struct ProjectionKey {
    gains: (Option<usize>, Option<usize>),
    saved: DocumentRevision,
    desired: DocumentRevision,
    applied: Option<(DspKey, AcceptedOutputSpan)>,
    dsp: Option<DspReply>,
    deferred: Option<DeferredEqStatus>,
    save: EqNotice,
    audio: EqNotice,
    compiler_failure: Option<CompilerOwnerFailure>,
    operation: Option<EqOperationStatus>,
    feedback: Option<String>,
    processing: Option<ProcessingProjectionKey>,
}
#[derive(Clone, PartialEq, Eq)]
struct ProcessingProjectionKey {
    available: bool,
    actual: Option<ProcessingWriteObservation>,
    actual_key: Option<Arc<DspKey>>,
    operation: Option<ProcessingOperationObservation>,
    filter_reason: Option<FilterInfeasibilityReason>,
    save: Option<EqOperationStatus>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum EqApplyNotice {
    Saved,
    Pending,
    WaitingForPlayback,
    Deferred(LiveDeferralReason, Option<EqApplyTarget>),
    Restarting,
    StartupPending(IntentStamp),
    StartupInterrupted(IntentStamp),
    StartupFailed(IntentStamp, DspReason),
    Rejected(Option<DspReason>),
    PreparationRejected,
    FilterUnavailable(FilterInfeasibilityReason),
    Interrupted,
    Applied,
}

pub(super) struct Coordinator {
    binding: Rc<Binding>,
    owner: Rc<dyn Owner>,
    state: Rc<RefCell<State>>,
    ready: Rc<Cell<bool>>,
    loaded: Cell<bool>,
    save_notice: Cell<Option<(OperationToken, EqOperationPhase)>>,
    apply_notice: Cell<Option<(DocumentRevision, EqApplyNotice)>>,
    awaiting_application: Cell<Option<DocumentRevision>>,
    apply_receipt: Cell<Option<CallbackReceipt>>,
    key: RefCell<Option<ProjectionKey>>,
    processing_key: RefCell<Option<ProcessingProjectionKey>>,
    current_output: Cell<Option<(u64, u64, u64, u32, u64)>>,
    waiting_for_explicit_playback: Cell<bool>,
    coefficient_cursor: RefCell<EqCoefficientCursor>,
    graph_intent: RefCell<Option<eq_graph::Intent>>,
    graph_actual: Cell<Option<ProcessingWriteObservation>>,
    graph_tuple: Cell<Option<(u32, kouphonic::pcm::Precision)>>,
    candidate_response: RefCell<Option<ResponseCopy>>,
    applied_response: RefCell<Option<ResponseCopy>>,
    view: slint::Weak<MainWindow>,
}
impl Coordinator {
    /// UI-thread integration handle for I/R tuple and immutable coefficient
    /// publications. Registration does not itself compile or admit live DSP.
    pub(super) fn graph_binding(&self) -> Rc<Binding> {
        self.binding.clone()
    }
    pub(super) fn attach(view: &MainWindow, app: Rc<Application>) -> Self {
        Self::attach_owner(view, app)
    }
    fn attach_owner(view: &MainWindow, owner: Rc<dyn Owner>) -> Self {
        let state = Rc::new(RefCell::new(State::default()));
        let ready = Rc::new(Cell::new(false));
        let binding = {
            let state = state.clone();
            let owner = owner.clone();
            let ready = ready.clone();
            let weak = view.as_weak();
            Binding::attach(
                view,
                OperationToken::new(1).expect("literal"),
                move |operation| {
                    let Some(view) = weak.upgrade() else { return Admission::Unavailable; };
                    if view.get_collection_recovery_visible() { return Admission::Busy; }
                    if !ready.get() {
                        return Admission::Unavailable;
                    }
                    if state.borrow().pending.is_some() || state.borrow().processing.is_some() {
                        return Admission::Busy;
                    }
                    match owner.action(operation.action, operation.base_document_revision) {
                        Ok(owner_token) => {
                            let mut s = state.borrow_mut();
                            s.feedback = None;
                            s.pending = Some(Pending {
                                editor_token: operation.token,
                                owner_token,
                                terminal: None,
                            });
                            Admission::Accepted
                        }
                        Err(error) => {
                            state.borrow_mut().feedback =
                                Some(format!("EQ action was not admitted: {error:?}."));
                            match error {
                                CommandAdmission::Busy | CommandAdmission::Full => Admission::Busy,
                                CommandAdmission::Closed => Admission::Unavailable,
                                _ => Admission::Rejected,
                            }
                        }
                    }
                },
            )
        };
        {
            let state = state.clone();
            let owner = owner.clone();
            let ready = ready.clone();
            binding.set_processing_submitter(move |revision, action| {
                if !ready.get() || !owner.supports_processing_documents() {
                    return Admission::Unavailable;
                }
                if state.borrow().pending.is_some() || state.borrow().processing.is_some() {
                    return Admission::Busy;
                }
                match owner.document_action(action, revision) {
                    Ok(owner_token) => {
                        let mut state = state.borrow_mut();
                        state.feedback = None;
                        state.processing = Some(PendingProcessing {
                            owner_token,
                            terminal: None,
                        });
                        Admission::Accepted
                    }
                    Err(error) => {
                        state.borrow_mut().feedback =
                            Some(format!("Processing action was not admitted: {error:?}."));
                        match error {
                            CommandAdmission::Busy | CommandAdmission::Full => Admission::Busy,
                            CommandAdmission::Closed => Admission::Unavailable,
                            _ => Admission::Rejected,
                        }
                    }
                }
            });
        }
        {
            let weak = Rc::downgrade(&binding);
            binding.on_graph_request(move |intent| {
                if let Some(binding) = weak.upgrade() {
                    binding.request_graph_preview(intent);
                }
            });
        }
        {
            let owner = owner.clone();
            let state = state.clone();
            let weak = view.as_weak();
            view.on_eq_retry_readback(move || {
                let Some(view) = weak.upgrade() else { return; };
                if !view.get_eq_readback_available() || !view.get_eq_visible()
                    || view.get_closing() || view.get_collection_recovery_visible()
                {
                    return;
                }
                let token=state.borrow().pending.as_ref().map(|p|p.owner_token)
                    .or_else(||state.borrow().processing.as_ref().map(|p|p.owner_token));
                let Some(token)=token else {return;};
                match owner.readback(token) {
                    Ok(()) => state.borrow_mut().feedback = None,
                    Err(error) => {
                        let message = format!("EQ outcome check was not admitted: {error:?}.");
                        state.borrow_mut().feedback = Some(message.clone());
                        setting_result(&view, NoticeOwner::EqualizerEdit, Severity::Error, &message);
                    }
                }
            });
        }
        Self {
            binding,
            owner,
            state,
            ready,
            loaded: Cell::new(false),
            save_notice: Cell::new(None),
            apply_notice: Cell::new(None),
            apply_receipt: Cell::new(None),
            awaiting_application: Cell::new(None),
            key: RefCell::new(None),
            processing_key: RefCell::new(None),
            current_output: Cell::new(None),
            waiting_for_explicit_playback: Cell::new(false),
            coefficient_cursor: RefCell::new(EqCoefficientCursor::default()),
            graph_intent: RefCell::new(None),
            graph_actual: Cell::new(None),
            graph_tuple: Cell::new(None),
            candidate_response: RefCell::new(None),
            applied_response: RefCell::new(None),
            view: view.as_weak(),
        }
    }
    /// Called from the existing UI lifecycle poll; this adds no timer. Unchanged
    /// publications do no editor projection, and hidden Binding does no graph work.
    pub(super) fn present(&self, snapshot: &ApplicationSnapshot) {
        use kouphonic::playback::device::DeviceState;
        // Source lookup can already be starting even before the device opens.
        self.waiting_for_explicit_playback.set(
            !snapshot.transport_stoppable
                && snapshot.playback.as_ref().is_none_or(|playback| {
                    matches!(playback.state, DeviceState::Stopped | DeviceState::Paused | DeviceState::Ended)
                }),
        );
        self.current_output
            .set(snapshot.playback.as_ref().and_then(|playback| {
                if !matches!(playback.state, DeviceState::Playing | DeviceState::Draining)
                    || playback.output_stop_acknowledged
                    || playback.failure.is_some()
                    || playback.teardown_failure.is_some()
                {
                    return None;
                }
                playback.output.as_ref().map(|output| {
                    (
                        playback.generation,
                        playback.device_generation,
                        playback.source_session,
                        output.format.sample_rate,
                        output.format.channel_mask,
                    )
                })
            }));
        let ready = snapshot.state == ApplicationState::Ready;
        self.ready.set(ready);
        if !self.loaded.get() && !ready {
            return;
        }
        self.loaded.set(true);
        self.present_eq(&snapshot.eq);
    }
    fn present_eq(&self, eq: &EqPresentation) {
        self.present_processing(eq);
        let pending = self.state.borrow().pending.clone();
        if let Some(p) = pending.filter(|p| p.terminal.is_none()) {
            match self.owner.take(p.owner_token) {
                Ok(Some(status)) if status.token == p.owner_token => {
                    if let Some(pending) = &mut self.state.borrow_mut().pending {
                        pending.terminal = Some(status);
                    }
                }
                Ok(_) | Err(CommandAdmission::Busy | CommandAdmission::Full) => (),
                Err(error) => {
                    self.state.borrow_mut().feedback = Some(format!(
                        "EQ operation result unavailable: {error:?}; no retry or save is assumed."
                    ))
                }
            }
        }
        let (result, status, feedback) = {
            let s = self.state.borrow();
            let status = s.pending.as_ref().and_then(|p| {
                p.terminal.clone().or_else(|| {
                    eq.operations
                        .iter()
                        .flatten()
                        .find(|o| o.token == p.owner_token)
                        .cloned()
                })
            });
            let result = s.pending.as_ref().and_then(|p| {
                // Snapshot terminal status is progress, not reservation
                // consumption. Only take() can release this mapped owner slot.
                p.terminal
                    .as_ref()
                    .or_else(|| {
                        status
                            .as_ref()
                            .filter(|s| s.phase == EqOperationPhase::Uncertain)
                    })
                    .and_then(|s| save_result(p, s, eq.saved.revision))
            });
            (result, status, s.feedback.clone())
        };
        self.present_save_notice(status.as_ref(), result.is_some(), eq.saved.revision);
        self.present_apply_notice(eq);
        if let Some(failure) = eq.compiler_failure
            && self.key.borrow().as_ref().is_none_or(|previous| previous.compiler_failure != Some(failure))
            && let Some(view) = self.view.upgrade()
        {
            setting_result(&view, NoticeOwner::EqualizerCompiler, Severity::Error, failure.message());
        }
        if result
            .as_ref()
            .is_some_and(|r| r.disposition != SaveDisposition::Uncertain)
        {
            self.state.borrow_mut().pending = None;
        }
        if let Some(view) = self.view.upgrade() {
            view.set_eq_readback_available(
                status
                    .as_ref()
                    .is_some_and(|s| s.phase == EqOperationPhase::Uncertain)
                    || self
                        .state
                        .borrow()
                        .processing
                        .as_ref()
                        .is_some_and(|pending| {
                            pending
                                .terminal
                                .as_ref()
                                .or_else(|| {
                                    eq.operations
                                        .iter()
                                        .flatten()
                                        .find(|status| status.token == pending.owner_token)
                                })
                                .is_some_and(|status| status.phase == EqOperationPhase::Uncertain)
                        }),
            );
        }
        let key = ProjectionKey {
            gains: (
                eq.gains.candidate().map(|p| Arc::as_ptr(p) as usize),
                eq.gains.applied().map(|p| Arc::as_ptr(p) as usize),
            ),
            saved: eq.saved.revision,
            desired: eq.desired.revision,
            applied: eq
                .applied
                .as_ref()
                .map(|p| (p.key.clone(), p.accepted_span)),
            dsp: eq.dsp.as_ref().map(|p| (**p).clone()),
            deferred: eq.deferred,
            save: eq.save_message.clone(),
            audio: eq.audio_message.clone(),
            compiler_failure: eq.compiler_failure,
            operation: status.clone(),
            feedback: feedback.clone(),
            processing: self.processing_key.borrow().clone(),
        };
        let terminal_consumed = result
            .as_ref()
            .is_some_and(|r| r.disposition != SaveDisposition::Uncertain);
        if self.key.borrow().as_ref() == Some(&key) && !terminal_consumed {
            self.present_graph(eq);
            return;
        }
        let operation = status
            .as_ref()
            .map(|s| match s.phase {
                EqOperationPhase::Queued | EqOperationPhase::Saving => "Saving profile…".into(),
                EqOperationPhase::Saved | EqOperationPhase::NoChange => String::new(),
                _ => s.message.to_string(),
            })
            .unwrap_or_else(|| eq.save_message.visible_text().unwrap_or("").to_string());
        let audio = eq.audio_message.visible_text().unwrap_or("");
        let compiler = eq.compiler_failure.map(|f| f.message()).unwrap_or("");
        let feedback = feedback.map(|s| s.to_string()).unwrap_or_default();
        let mut effective = operation;
        for detail in [audio, feedback.as_str(), compiler] {
            if !detail.is_empty() {
                if !effective.is_empty() {
                    effective.push_str(" · ");
                }
                effective.push_str(detail);
            }
        }
        *self.key.borrow_mut() = Some(key);
        self.binding.publish(
            EditorViewModel {
                saved: (*eq.saved).clone(),
                dsp: eq.dsp.as_ref().map(|p| (**p).clone()),
                applied: eq.applied.as_ref().map(|p| (**p).clone()),
                deferred: eq.deferred,
                effective_status: effective,
            },
            result.as_ref(),
        );
        self.binding.publish_gain(&eq.gains);
        self.present_graph(eq);
    }
    fn present_processing(&self, eq: &EqPresentation) {
        if !self.owner.supports_processing_documents() {
            return;
        }
        let pending = self.state.borrow().processing.clone();
        if let Some(pending) = pending.as_ref().filter(|p| p.terminal.is_none()) {
            match self.owner.take(pending.owner_token) {
                Ok(Some(status)) if status.token == pending.owner_token => {
                    if let Some(pending) = &mut self.state.borrow_mut().processing {
                        pending.terminal = Some(status);
                    }
                }
                Ok(_) | Err(CommandAdmission::Busy | CommandAdmission::Full) => (),
                Err(error) => {
                    self.state.borrow_mut().feedback = Some(format!(
                        "Processing result unavailable: {error:?}; the original request remains pending."
                    ))
                }
            }
        }
        let pending = self.state.borrow().processing.clone();
        let save = pending.as_ref().and_then(|pending| {
            pending.terminal.clone().or_else(|| {
                eq.operations
                    .iter()
                    .flatten()
                    .find(|status| status.token == pending.owner_token)
                    .cloned()
            })
        });
        // A terminal snapshot is progress only. The original take() must have
        // consumed the save outcome before the UI forgets its owner identity.
        let consumed = pending
            .as_ref()
            .and_then(|p| p.terminal.as_ref())
            .is_some_and(|status| match status.phase {
                EqOperationPhase::Saved | EqOperationPhase::NoChange => status
                    .document_revision
                    .is_some_and(|revision| revision <= eq.saved.revision),
                EqOperationPhase::Rejected
                | EqOperationPhase::Interrupted
                | EqOperationPhase::Superseded => true,
                _ => false,
            });
        self.present_save_notice(save.as_ref(), consumed, eq.saved.revision);
        if consumed {
            self.state.borrow_mut().processing = None;
        }
        if let Some(view) = self.view.upgrade()
            && pending.is_some()
        {
            view.set_eq_readback_available(
                save.as_ref()
                    .is_some_and(|status| status.phase == EqOperationPhase::Uncertain),
            );
        }
        let operation = eq
            .processing_operation
            .filter(|operation| {
                pending
                    .as_ref()
                    .is_none_or(|pending| pending.owner_token == operation.token)
            })
            .or_else(|| {
                save.as_ref().and_then(|status| {
                    let phase = match status.phase {
                        EqOperationPhase::Queued | EqOperationPhase::Saving => {
                            ProcessingOperationPhase::WaitingForDurable
                        }
                        EqOperationPhase::Uncertain => ProcessingOperationPhase::Unknown,
                        _ => return None,
                    };
                    Some(ProcessingOperationObservation {
                        token: status.token,
                        document: status.base_revision,
                        phase,
                    })
                })
            });
        // Do not clear Binding's submitted latch before this exact request is
        // observed. No anonymous equal Saved snapshot can re-enable a replay.
        if pending.is_some()
            && save.is_none()
            && !eq.processing_operation.is_some_and(|operation| {
                Some(operation.token) == pending.as_ref().map(|p| p.owner_token)
            })
        {
            return;
        }
        let available = self.ready.get()
            && self.state.borrow().pending.is_none()
            && self.state.borrow().processing.is_none();
        let pair = self.current_processing_pair(eq);
        let key = ProcessingProjectionKey {
            available,
            actual: pair.as_ref().map(|pair| pair.0),
            actual_key: pair.map(|pair| pair.1),
            operation,
            filter_reason: eq.filter_infeasibility,
            save,
        };
        if self.processing_key.borrow().as_ref() != Some(&key) {
            self.binding.publish_processing_graph_status(
                key.available,
                key.actual.zip(key.actual_key.clone()),
                key.operation,
                key.filter_reason,
            );
            *self.processing_key.borrow_mut() = Some(key);
        }
    }
    fn present_save_notice(
        &self,
        status: Option<&EqOperationStatus>,
        consumed: bool,
        current: DocumentRevision,
    ) {
        let Some(status) = status else { return };
        if status.phase == EqOperationPhase::Saved && status.document_revision != Some(current) {
            return;
        }
        let identity = (status.token, status.phase);
        let severity = match status.phase {
            EqOperationPhase::Saved | EqOperationPhase::NoChange if consumed => Severity::Info,
            EqOperationPhase::Rejected | EqOperationPhase::Interrupted
            | EqOperationPhase::Superseded | EqOperationPhase::Uncertain => Severity::Error,
            EqOperationPhase::Saving => {
                self.save_notice.set(Some(identity));
                return;
            }
            _ => return,
        };
        if self.save_notice.replace(Some(identity)) == Some(identity) {
            return;
        }
        if let Some(view) = self.view.upgrade() {
            if status.phase == EqOperationPhase::Saved {
                resolve_callback(&view, NoticeOwner::EqualizerSave);
                self.awaiting_application.set(Some(current));
                self.apply_notice.set(None);
                return;
            }
            let text = match status.phase {
                EqOperationPhase::NoChange => "Equalizer settings already match the saved settings.",
                _ => status.message.as_ref(),
            };
            setting_result(&view, NoticeOwner::EqualizerSave, severity, text);
        }
    }

    fn present_apply_notice(&self, eq: &EqPresentation) {
        let Some(document) = self.awaiting_application.get() else { return };
        let Some(view) = self.view.upgrade() else { return };
        if eq.saved.revision != document {
            // The owner can publish a newer durable document before the UI
            // consumes its save result. Retire the old action in the same row.
            if eq.saved.revision > document {
                if let Some(receipt) = self.apply_receipt.get() {
                    update_setting_result_state(
                        &view, receipt, Severity::Info, "Newer EQ settings saved.", NoticeAction::None,
                    );
                }
                self.awaiting_application.set(None);
            }
            return;
        }
        let operation = eq.processing_operation.filter(|operation| operation.document == document);
        let deferred = eq.deferred.filter(|status| status.document == document);
        let reply = eq.dsp.as_ref().filter(|reply| reply.key.document_revision == document);
        let target = eq.apply_target.filter(|target| target.revision == document);
        let preparation_rejected = eq.audio_message.kind() == EqNoticeKind::ApplyRejected(document);
        let waiting_for_playback = self.waiting_for_explicit_playback.get();
        let previous_notice = self.apply_notice.get();
        let notice = if let Some(status) = deferred {
            match status.start {
                DeferredStartState::AwaitingNewPlayback if eq.applying_revision == Some(document) => EqApplyNotice::Restarting,
                DeferredStartState::AwaitingNewPlayback if preparation_rejected && target.is_none() => EqApplyNotice::PreparationRejected,
                DeferredStartState::AwaitingNewPlayback => EqApplyNotice::Deferred(status.reason, target),
                DeferredStartState::StartupPending(intent) => EqApplyNotice::StartupPending(intent),
                DeferredStartState::StartupInterrupted(intent) => EqApplyNotice::StartupInterrupted(intent),
                DeferredStartState::StartupFailed { intent, reason } => EqApplyNotice::StartupFailed(intent, reason),
            }
        } else if Self::confirmed_processing_pair(eq).is_some_and(|(actual, key)| {
            key.document_revision == document
                && matches!(actual.phase(), ProcessingSpanPhase::SettledNewOnly(_))
        }) || (!self.owner.supports_processing_documents()
            && (operation.is_some_and(|op| op.phase == ProcessingOperationPhase::Applied)
                || eq.applied.as_ref().is_some_and(|applied| applied.key.document_revision == document)))
        {
            if let Some(reason) = eq.filter_infeasibility.filter(|_| {
                eq.processing_applied_key.as_ref().is_some_and(|key| key.document_revision == document)
            }) {
                EqApplyNotice::FilterUnavailable(reason)
            } else {
                EqApplyNotice::Applied
            }
        } else if preparation_rejected {
            EqApplyNotice::PreparationRejected
        } else if let Some(reply) = reply.filter(|reply| reply.state == DspState::Rejected) {
            EqApplyNotice::Rejected(reply.reason)
        } else {
            use ProcessingOperationPhase::*;
            match operation.map(|operation| operation.phase) {
                Some(PendingUnsent {
                    reason: ProcessingPendingReason::PausedUntilExplicitResume, ..
                }) => EqApplyNotice::WaitingForPlayback,
                Some(Interrupted) => EqApplyNotice::Interrupted,
                Some(RefusedDeferred) => {
                    EqApplyNotice::Deferred(LiveDeferralReason::Unqualified, None)
                }
                Some(
                    PendingUnsent { .. } | Preparing(_) | Reserved(_) | CommittedAwaitingPublication
                    | AwaitingCutover | AwaitingWrite,
                ) => {
                    if waiting_for_playback {
                        EqApplyNotice::WaitingForPlayback
                    } else {
                        EqApplyNotice::Pending
                    }
                }
                _ if eq.audio_message.kind() == EqNoticeKind::WaitingForPlayback(document)
                    || (waiting_for_playback && previous_notice.is_none_or(|(_, notice)| {
                        matches!(notice, EqApplyNotice::Saved | EqApplyNotice::Pending | EqApplyNotice::WaitingForPlayback)
                    })) =>
                {
                    EqApplyNotice::WaitingForPlayback
                }
                _ if previous_notice.is_none() => EqApplyNotice::Saved,
                _ => return,
            }
        };
        let previous = self.apply_notice.replace(Some((document, notice)));
        if previous == Some((document, notice)) {
            return;
        }
        let publish = |severity, text: &str, action| {
            let updated = self.apply_receipt.get().is_some_and(|receipt| {
                update_setting_result_state(&view, receipt, severity, text, action)
            });
            if !updated && previous.is_none() {
                self.apply_receipt.set(setting_result_with_action(
                    &view, NoticeOwner::EqualizerApply, severity, text, action,
                ));
            }
        };
        let (severity, text) = match notice {
            EqApplyNotice::Saved => (Severity::Info, "Equalizer settings saved."),
            EqApplyNotice::Pending =>
                (Severity::Progress, "EQ settings saved. Applying to playback…"),
            EqApplyNotice::Restarting =>
                (Severity::Progress, "Restarting playback to apply saved EQ settings…"),
            EqApplyNotice::StartupPending(_) =>
                (Severity::Progress, "Applying saved EQ settings at playback start…"),
            EqApplyNotice::StartupInterrupted(_) =>
                (Severity::Info, "EQ settings remain saved. Applying them was interrupted."),
            EqApplyNotice::WaitingForPlayback => (Severity::Info, EqNotice::WAITING_FOR_PLAYBACK_TEXT),
            EqApplyNotice::Deferred(reason, target) => {
                let reason = match reason {
                    LiveDeferralReason::ResourceLimit => "Live update exceeds the resource limit.",
                    LiveDeferralReason::Unqualified => "Live update unavailable for this source or output.",
                };
                let (instruction, action) = if let Some(target) = target {
                    ("Apply now to restart this track from the current position.", NoticeAction::ApplyEq(target))
                } else {
                    ("Stop and press Play or start a track manually to try again.", NoticeAction::None)
                };
                let text = if target.is_some() {
                    format!("EQ saved. {instruction} {reason}")
                } else {
                    format!("EQ saved. {reason} {instruction}")
                };
                publish(Severity::Error, &text, action);
                return;
            }
            EqApplyNotice::StartupFailed(_, reason) => {
                let text = format!("Saved EQ settings could not start playback ({reason:?}).");
                publish(Severity::Error, &text, NoticeAction::None);
                return;
            }
            EqApplyNotice::Rejected(reason) => {
                let text = reason.map_or_else(
                    || "EQ settings saved, but processing could not be applied.".into(),
                    |reason| format!("EQ settings saved, but processing could not be applied ({reason:?})."),
                );
                publish(Severity::Error, &text, NoticeAction::None);
                return;
            }
            EqApplyNotice::PreparationRejected => (Severity::Error, eq.audio_message.as_ref()),
            EqApplyNotice::FilterUnavailable(reason) => {
                let text = format!("EQ filters could not be applied ({reason:?}). Playback continues without those filters.");
                publish(Severity::Error, &text, NoticeAction::None);
                return;
            }
            EqApplyNotice::Interrupted => (Severity::Info, "Applying the saved EQ settings was interrupted."),
            EqApplyNotice::Applied => {
                self.awaiting_application.set(None);
                (Severity::Info, "EQ settings applied to playback.")
            }
        };
        publish(severity, text, NoticeAction::None);
    }

    fn current_processing_pair(
        &self,
        eq: &EqPresentation,
    ) -> Option<(ProcessingWriteObservation, Arc<DspKey>)> {
        let (actual, key) = Self::confirmed_processing_pair(eq)?;
        let (epoch, device, source, rate, mask) = self.current_output.get()?;
        (key.identity.output_epoch == epoch
            && key.identity.device_generation == device
            && key.identity.source_generation == source
            && key.rate == rate
            && u64::from(key.layout.mask()) == mask)
            .then(|| (actual, key.clone()))
    }
    fn confirmed_processing_pair(
        eq: &EqPresentation,
    ) -> Option<(ProcessingWriteObservation, &Arc<DspKey>)> {
        let actual = eq.processing_applied?;
        let key = eq.processing_applied_key.as_ref()?;
        let stamp = actual.intent().stamp();
        let content = actual.content();
        if content.identity() != key.identity
            || !content.transaction().matches(key.identity)
            || key.document_revision != stamp.document
            || key.profile_id != stamp.profile
            || key.profile_revision != stamp.profile_revision
            || key.dsp_revision != stamp.revision
        {
            return None;
        }
        Some((actual, key))
    }
    /// Existing lifecycle tick only. Hidden calls neither advance the I cursor
    /// nor copy coefficient lists, evaluate curves or add a graph poll/wake.
    fn present_graph(&self, eq: &EqPresentation) {
        let visible = self.binding.graph_exposed();
        let update = self
            .coefficient_cursor
            .borrow_mut()
            .take_changed(&eq.coefficients, visible);
        if !visible {
            return;
        }
        let projection = update
            .as_ref()
            .map(|u| &u.projection)
            .unwrap_or(&eq.coefficients);
        let processing_documents = self.owner.supports_processing_documents();
        let current_pair = if processing_documents {
            self.current_processing_pair(eq)
        } else {
            None
        };
        let applied = projection.applied().filter(|candidate| {
            eq.applied
                .as_ref()
                .is_some_and(|actual| candidate.matches_applied(actual))
                && (!processing_documents
                    || current_pair.as_ref()
                        .is_some_and(|(actual, key)| {
                            actual.phase()
                                == ProcessingSpanPhase::SettledNewOnly(ProcessingMode::Filtered)
                                && key.as_ref() == candidate.key()
                                && actual.intent().matches_profile(candidate.profile())
                                && candidate.accepted_span().is_some_and(|span| {
                                    span.output_epoch
                                        == actual.content().transaction().output_epoch()
                                        && span.span == actual.content().content_output()
                                })
                        }))
        });
        // Output can become current after the coefficient cursor has already
        // observed the write. Re-evaluate even when geometry and intent agree.
        let actual_write = applied.and(current_pair.as_ref()).map(|(actual, _)| *actual);
        let actual_changed = self.graph_actual.replace(actual_write) != actual_write;
        if applied.is_none() {
            // Also runs on equal projection identity: the canonical span may
            // have changed while an old coefficient snapshot is still present.
            self.binding.withhold_graph_actual();
        }
        // These private-constructed snapshots bind a real compiler/output tuple;
        // output-format preferences alone cannot establish processing precision.
        let tuple = projection
            .candidate()
            .or(applied)
            .map(|s| (s.key().rate, s.key().precision));
        if let Some(tuple) = tuple.filter(|tuple| Some(*tuple) != self.graph_tuple.get()) {
            self.graph_tuple.set(Some(tuple));
            self.binding.set_preview_tuple(tuple.0, tuple.1);
        }
        if update.is_none() && !actual_changed
            && self
                .binding
                .graph_intent_matches(self.graph_intent.borrow().as_ref())
        {
            return;
        }
        let Some(intent) = self.binding.graph_intent() else {
            return;
        };
        *self.graph_intent.borrow_mut() = Some(intent.clone());
        let saved_profile = eq
            .saved
            .profiles
            .as_slice()
            .iter()
            .find(|p| p.id == intent.shape.profile);
        let candidate = projection.candidate().filter(|s| {
            s.accepted_span().is_none()
                && s.key().document_revision == eq.saved.revision
                && saved_profile.is_some_and(|p| p == s.profile())
        });
        // The last-applied geometry may also preview an exactly identical saved
        // profile, but an older/deleted profile never becomes the new candidate.
        let preview = candidate
            .or_else(|| applied.filter(|s| saved_profile.is_some_and(|p| p == s.profile())));
        let mut saved_or_draft = preview.and_then(|s| {
            self.checked_response(s, &intent, &self.candidate_response)
                .ok()
        });
        let preview_current = candidate.is_some() && saved_or_draft.is_some();
        if saved_or_draft.is_none() {
            // A scalar/source recompile may temporarily withdraw its candidate.
            // Keep only exactly matching earlier rounded geometry, with an
            // explicit retained-preview legend, until a fresh identity arrives.
            saved_or_draft = self.retained_response(&intent);
        }
        let actual = applied.and_then(|s| {
            let expected = eq_graph::Intent {
                shape: eq_graph::Shape {
                    profile: s.profile().id,
                    enabled: s.profile().enabled,
                    points: s.profile().points.clone(),
                },
                rate: s.key().rate,
                precision: s.key().precision,
                draft: false,
                fallback: false,
            };
            self.checked_response(s, &expected, &self.applied_response)
                .ok()
                .map(|response| (s.key().clone(), response))
        });
        let preview_error = projection
            .unavailable()
            .filter(|failure| {
                let key = &failure.key;
                key.document_revision == eq.saved.revision
                    && saved_profile.is_some_and(|p| {
                        key.profile_id == p.id && key.profile_revision == p.revision
                    })
                    && key.rate == intent.rate
                    && key.precision == intent.precision
                    && !intent.draft
            })
            .map(|failure| failure.error);
        let publication = eq_graph::Publication {
            intent,
            saved_or_draft,
            preview_current,
            display_only: false,
            preview_error,
            disabled_preview: None,
            applied: actual,
        };
        let result = if let Some(pair) = &current_pair {
            self.graph_binding().inject_processing_graph(publication, pair)
        } else {
            self.graph_binding().inject_graph(publication)
        };
        if let Err(error) = result {
            self.binding
                .feedback(&format!("Coefficient projection was refused: {error:?}."));
        }
    }
    fn checked_response(
        &self,
        snapshot: &EqCoefficientSnapshot,
        intent: &eq_graph::Intent,
        cache: &RefCell<Option<ResponseCopy>>,
    ) -> Result<RoundedResponse, eq_graph::GraphError> {
        let key = snapshot.key();
        if key.profile_id != snapshot.profile().id
            || key.profile_id != intent.shape.profile
            || snapshot.profile().enabled != intent.shape.enabled
            || key.profile_revision != snapshot.profile().revision
            || snapshot.numerical_policy() != kouphonic::processing::eq::NUMERICAL_POLICY
            || key.rate != intent.rate
            || key.precision != intent.precision
        {
            return Err(eq_graph::GraphError::Identity);
        }
        let response = copied_response(cache, snapshot)?;
        if !response.validates(intent, snapshot.profile().enabled) {
            return Err(eq_graph::GraphError::Identity);
        }
        Ok(response)
    }
    fn retained_response(&self, intent: &eq_graph::Intent) -> Option<RoundedResponse> {
        for cache in [&self.candidate_response, &self.applied_response] {
            let cache = cache.borrow();
            if let Some(copy) = cache.as_ref().filter(|copy| {
                copy.profile == intent.shape.profile
                    && copy.response.validates(intent, intent.shape.enabled)
            }) {
                return Some(copy.response.clone());
            }
        }
        None
    }
}
fn save_result(
    p: &Pending,
    status: &EqOperationStatus,
    saved: DocumentRevision,
) -> Option<SaveResult> {
    let revision = status.document_revision;
    let disposition = match status.phase {
        EqOperationPhase::Saved | EqOperationPhase::NoChange => {
            if saved < revision? {
                return None;
            }
            SaveDisposition::Durable
        }
        EqOperationPhase::Rejected => {
            SaveDisposition::Rejected(status.failure.unwrap_or(SaveFailure::Invalid))
        }
        EqOperationPhase::Interrupted => {
            SaveDisposition::Rejected(status.failure.unwrap_or(SaveFailure::WriterStopped))
        }
        EqOperationPhase::Superseded => SaveDisposition::Rejected(SaveFailure::StaleRevision),
        EqOperationPhase::Uncertain => SaveDisposition::Uncertain,
        EqOperationPhase::Queued | EqOperationPhase::Saving => return None,
    };
    Some(SaveResult {
        token: p.editor_token,
        document_revision: revision.unwrap_or(saved),
        disposition,
    })
}

#[cfg(test)]
#[path = "../../dev/tests/eq_ui_coordinator.rs"]
mod tests;
#[cfg(test)]
pub(super) use tests::attach_legacy_projection;
