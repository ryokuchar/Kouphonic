// GPL-3.0-only. UI-thread adapter; owner callback must enqueue without I/O.
use super::{
    EqGraphTick, EqPointRow, EqScalarView, MainWindow, eq_editor::*, eq_graph, eq_graph_ui::GraphUi,
    notification_root::setting_result, notifications::{Owner as NoticeOwner, Severity},
};
use kouphonic::eq_contract::*;
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

type GraphRequester = Rc<dyn Fn(eq_graph::Intent)>;
type GraphVisibility = Rc<dyn Fn(bool)>;
type ProcessingSubmitter = Rc<dyn Fn(DocumentRevision, ProcessingDocumentAction) -> Admission>;

pub struct Binding {
    editor: RefCell<Editor>,
    view: slint::Weak<MainWindow>,
    submit: Rc<dyn Fn(ProfileOperation) -> Admission>,
    processing_submit: RefCell<Option<ProcessingSubmitter>>,
    processing_available: Cell<bool>,
    processing_submitted: Cell<bool>,
    processing_graph_key: RefCell<Option<Arc<DspKey>>>,
    injected_processing_graph: RefCell<Option<(ProcessingWriteObservation, Arc<DspKey>)>>,
    processing_observation: RefCell<
        Option<(
            Option<ProcessingWriteObservation>,
            Option<ProcessingOperationObservation>,
            Option<FilterInfeasibilityReason>,
        )>,
    >,
    points: Rc<VecModel<EqPointRow>>,
    scalars: Rc<VecModel<EqScalarView>>,
    names: Rc<VecModel<SharedString>>,
    profile_ids: Rc<VecModel<SharedString>>,
    /// Last actual tuple or explicit stopped fallback. No device lookup here.
    preview_tuple: RefCell<Option<(u32, kouphonic::pcm::Precision)>>,
    wheel_timer: slint::Timer,
    graph: RefCell<GraphUi>,
    graph_timer: slint::Timer,
    graph_scheduled: Cell<bool>,
    graph_requester: RefCell<Option<GraphRequester>>,
    graph_request_pending: RefCell<Option<eq_graph::Intent>>,
    graph_visibility: RefCell<Option<GraphVisibility>>,
    graph_visible: Cell<bool>,
    window_active: Cell<bool>,
    graph_ticks: Rc<VecModel<EqGraphTick>>,
    gain: RefCell<super::eq_gain_ui::GainUi>,
    _popup_motion: super::eq_popup_motion::PopupMotion,
}
impl Binding {
    #[allow(
        dead_code,
        reason = "Retained staging helper for isolated component consumers"
    )]
    pub fn attach_staged(view: &MainWindow) -> Rc<Self> {
        Self::attach(view, OperationToken::new(1).expect("literal"), |_| {
            Admission::Unavailable
        })
    }
    /// Register exactly once. Callback returns synchronous *admission*, never
    /// durable success. It must not synchronously reenter this Binding.
    pub fn attach(
        view: &MainWindow,
        first_token: OperationToken,
        submit: impl Fn(ProfileOperation) -> Admission + 'static,
    ) -> Rc<Self> {
        let binding = Rc::new(Self {
            editor: RefCell::new(Editor::new(first_token)),
            view: view.as_weak(),
            submit: Rc::new(submit),
            processing_submit: RefCell::new(None),
            processing_available: Cell::new(false),
            processing_submitted: Cell::new(false),
            processing_graph_key: RefCell::new(None),
            injected_processing_graph: RefCell::new(None),
            processing_observation: RefCell::new(None),
            points: Rc::new(VecModel::default()),
            scalars: Rc::new(VecModel::default()),
            names: Rc::new(VecModel::default()),
            profile_ids: Rc::new(VecModel::default()),
            preview_tuple: RefCell::new(None),
            wheel_timer: slint::Timer::default(),
            graph: RefCell::new(GraphUi::new(view)),
            graph_timer: slint::Timer::default(),
            graph_scheduled: Cell::new(false),
            graph_requester: RefCell::new(None),
            graph_request_pending: RefCell::new(None),
            graph_visibility: RefCell::new(None),
            graph_visible: Cell::new(false),
            window_active: Cell::new(true),
            graph_ticks: Rc::new(VecModel::default()),
            gain: RefCell::new(super::eq_gain_ui::GainUi::default()),
            _popup_motion: super::eq_popup_motion::PopupMotion::attach(view),
        });
        view.set_eq_points(ModelRc::from(binding.points.clone()));
        view.set_eq_scalars(ModelRc::from(binding.scalars.clone()));
        view.set_eq_profile_names(ModelRc::from(binding.names.clone()));
        view.set_eq_profile_ids(ModelRc::from(binding.profile_ids.clone()));
        view.set_eq_graph_ticks(ModelRc::from(binding.graph_ticks.clone()));
        {
            let binding = binding.clone();
            view.on_eq_processing_bypass_requested(move |bypassed| {
                let revision = {
                    let editor = binding.editor.borrow();
                    if !binding.processing_available.get() || !editor.editable() || editor.transaction.is_some() || editor.pending() { return; }
                    let Some(saved) = editor.view().map(|view| &view.saved) else { return; };
                    if saved.processing_bypassed == bypassed { return; }
                    saved.revision
                };
                // The Application callback allocates its own globally unique
                // operation identity and retains the original complete writer.
                // This surface cannot manufacture a token or durable/live ACK.
                let submit = binding.processing_submit.borrow().clone();
                if let Some(submit) = submit {
                    match submit(revision, ProcessingDocumentAction::SetBypassed(bypassed)) {
                        Admission::Accepted => {
                            binding.processing_submitted.set(true);
                            binding.processing_available.set(false);
                        }
                        Admission::Busy => binding.editor.borrow_mut().notice = "Processing settings are busy; retry after the current operation completes.".into(),
                        Admission::Rejected => binding.editor.borrow_mut().notice = "Processing settings request was refused; saved settings are unchanged.".into(),
                        Admission::Unavailable => binding.editor.borrow_mut().notice = "Processing settings are unavailable.".into(),
                    }
                }
                binding.project();
            });
        }
        {
            let binding = binding.clone();
            view.on_eq_graph_start(move || {
                if !binding.window_active.get() {
                    return;
                }
                binding.graph_scheduled.set(true);
                binding.dispatch_graph_request();
                binding.graph.borrow_mut().start();
                binding.graph_scheduled.set(false);
                binding.project();
            });
        }
        {
            let binding = binding.clone();
            view.on_eq_graph_ready(move || {
                binding.graph.borrow_mut().collect();
                binding.project();
            });
        }
        macro_rules! on {
            ($name:ident, |$editor:ident,$submit:ident $(,$arg:ident)*| $body:block) => {{
                let binding=binding.clone();
                view.$name(move |$($arg),*| { binding.change(|$editor,$submit| $body); });
            }};
        }
        // Profile dialog callbacks remain guarded even when invoked directly
        // through cached accessibility or a previously registered UI adapter.
        macro_rules! profile_on {
            ($name:ident, |$editor:ident,$submit:ident $(,$arg:ident)*| $body:block) => {{
                let binding=binding.clone();
                view.$name(move |$($arg),*| { binding.profile_change(|$editor,$submit| $body); });
            }};
        }
        on!(on_eq_open, |editor, _submit| {
            editor.open();
        });
        profile_on!(on_eq_close, |editor, submit| {
            editor.navigate(Navigation::Close, submit);
        });
        profile_on!(on_eq_name_edited, |editor, _submit, text| {
            editor.dialog_name(text.as_str());
        });
        profile_on!(on_eq_dialog_copy_edited, |editor, _submit, checked| {
            editor.dialog_copy_current(checked);
        });
        profile_on!(on_eq_dialog_create, |editor, submit| {
            if matches!(editor.dialog, Some(Dialog::New { .. })) {
                editor.accept_dialog(submit);
            }
        });
        on!(on_eq_edit, |editor, _submit, token, text| {
            if let Some(token) = token_id(&token) {
                editor.edit_text(token, text.as_str());
            }
        });
        on!(on_eq_move, |editor, _submit, token, value| {
            if let Some(token) = token_id(&token) {
                editor.slider(token, f64::from(value));
            }
        });
        on!(on_eq_increment, |editor, _submit, token, steps| {
            if let Some(token) = token_id(&token) {
                editor.step(token, steps);
            }
        });
        {
            let binding = binding.clone();
            view.on_eq_wheel(move |token, steps| {
                let Some(token) = token_id(&token) else {
                    return;
                };
                binding.change(|editor, _submit| editor.step(token, steps));
                if !binding
                    .editor
                    .borrow()
                    .transaction
                    .as_ref()
                    .is_some_and(|t| t.token == token)
                {
                    return;
                }
                let weak = Rc::downgrade(&binding);
                binding.wheel_timer.start(
                    slint::TimerMode::SingleShot,
                    std::time::Duration::from_millis(150),
                    move || {
                        if let Some(binding) = weak.upgrade() {
                            binding.change(|editor, submit| editor.complete(token, submit));
                        }
                    },
                );
            });
        }
        on!(on_eq_set_scalar, |editor, _submit, token, value| {
            if let Some(token) = token_id(&token) {
                editor.edit_text(token, &value.to_string());
            }
        });
        on!(on_eq_finish, |editor, submit, token, blur| {
            if let Some(token) = token_id(&token) {
                if blur {
                    editor.blur(token, submit);
                } else {
                    editor.complete(token, submit);
                }
            }
        });
        on!(on_eq_cancel, |editor, _submit, token| {
            if let Some(token) = token_id(&token) {
                editor.cancel(token);
            }
        });
        on!(on_eq_select_point, |editor, _submit, id, numeric| {
            if let Some(id) = point_id(&id) {
                editor.select(id, numeric);
            }
        });
        profile_on!(on_eq_action, |editor, submit, kind, value| {
            handle_action(editor, submit, kind, value.as_str());
        });
        {
            let binding = binding.clone();
            view.on_eq_begin(move |id, index| {
                // 0..4 are text fields; 5..9 are explicit scalar gestures.
                // Keep one existing root callback, with a bounded typed decode.
                let gesture = (5..10).contains(&index);
                let token = field(&id, if gesture { index - 5 } else { index })
                    .and_then(|field| {
                        let mut editor = binding.editor.borrow_mut();
                        if gesture {
                            editor.begin_gesture(field).ok()
                        } else {
                            editor.begin(field).ok()
                        }
                    })
                    .map(|t| t.get().to_string());
                binding.project();
                token.unwrap_or_default().into()
            });
        }
        {
            let binding = binding.clone();
            view.on_eq_graph_hit(move |x, y, plot_width| {
                if !plot_width.is_finite() || plot_width <= 0. || !x.is_finite() || !y.is_finite() {
                    return;
                }
                let mut editor = binding.editor.borrow_mut();
                let ids: Vec<_> = editor
                    .rows()
                    .into_iter()
                    .filter(|point| {
                        let (px, py) = marker(
                            editor
                                .preview_scalar(Field::Point(point.id, PointField::Frequency))
                                .unwrap_or(point.frequency_hz.get()),
                            editor
                                .preview_scalar(Field::Point(point.id, PointField::Gain))
                                .unwrap_or(point.gain_db.get()),
                        );
                        let py = binding.graph.borrow().range().y(24. - py * 48.);
                        (px - f64::from(x)).abs() <= 10. / f64::from(plot_width)
                            && (py - f64::from(y)).abs() <= 0.06
                    })
                    .map(|p| p.id)
                    .collect();
                if let Some(id) = editor.marker_hit(&ids) {
                    editor.select(id, false);
                }
                drop(editor);
                binding.project();
            });
        }
        binding.project();
        binding
    }
    fn profile_change(&self, f: impl FnOnce(&mut Editor, &mut dyn FnMut(ProfileOperation) -> Admission)) {
        if self.view.upgrade().is_none_or(|view| view.get_collection_recovery_visible()) {
            return;
        }
        self.change(f);
    }
    fn change(&self, f: impl FnOnce(&mut Editor, &mut dyn FnMut(ProfileOperation) -> Admission)) {
        f(&mut self.editor.borrow_mut(), &mut |op| (self.submit)(op));
        self.project();
    }
    /// Only call on the UI thread with the coordinator's latest cohesive facts.
    /// SaveResult is optional; a snapshot alone never invents an operation ACK.
    pub fn publish(&self, view: EditorViewModel, result: Option<&SaveResult>) {
        let mut editor = self.editor.borrow_mut();
        editor.publish(view, result, &mut |op| (self.submit)(op));
        if result.is_some_and(|result| {
            matches!(result.disposition, SaveDisposition::Rejected(_) | SaveDisposition::Uncertain)
        }) && let Some(view) = self.view.upgrade()
        {
            // The coordinator publishes the original save failure. The edit
            // projection still explains why the correction draft was retained.
            view.set_eq_notice(editor.notice.as_str().into());
        }
        drop(editor);
        self.project();
    }
    /// Root integration installs one non-I/O intent callback. It must allocate
    /// the operation token in the Application's existing aggregate ledger.
    pub fn set_processing_submitter(
        &self,
        submit: impl Fn(DocumentRevision, ProcessingDocumentAction) -> Admission + 'static,
    ) {
        self.processing_submit.replace(Some(Rc::new(submit)));
        self.project();
    }
    /// Cohesive A/R observations only. `available` is current owner admission,
    /// independent of Saved, and an observation is never derived from a checkbox.
    /// After an admitted click the root must publish the original operation's
    /// state before re-enabling this surface; no replacement is replayed here.
    #[cfg(test)]
    pub fn publish_processing_status(
        &self,
        available: bool,
        actual: Option<ProcessingWriteObservation>,
        operation: Option<ProcessingOperationObservation>,
        filter_reason: Option<FilterInfeasibilityReason>,
    ) {
        self.publish_processing_state(available, actual, None, operation, filter_reason);
    }
    /// I/A supplies its paired actual observation and immutable effective key.
    /// These existing DTOs are data, never a numerical/admission permit.
    pub fn publish_processing_graph_status(
        &self,
        available: bool,
        actual: Option<(ProcessingWriteObservation, Arc<DspKey>)>,
        operation: Option<ProcessingOperationObservation>,
        filter_reason: Option<FilterInfeasibilityReason>,
    ) {
        let (actual, key) = match actual {
            Some((actual, key)) => (Some(actual), Some(key)),
            None => (None, None),
        };
        self.publish_processing_state(available, actual, key, operation, filter_reason);
    }
    fn publish_processing_state(
        &self,
        available: bool,
        actual: Option<ProcessingWriteObservation>,
        key: Option<Arc<DspKey>>,
        operation: Option<ProcessingOperationObservation>,
        filter_reason: Option<FilterInfeasibilityReason>,
    ) {
        self.processing_available.set(available);
        self.processing_submitted.set(false);
        self.processing_observation
            .replace(Some((actual, operation, filter_reason)));
        self.processing_graph_key.replace(key);
        if !self.injected_processing_graph_is_current()
            || self.current_processing_graph_key().is_none()
        {
            self.graph.borrow_mut().withhold_actual();
            self.injected_processing_graph.borrow_mut().take();
        }
        self.project();
    }
    /// I supplies its actual immutable captured gain result; hidden calls format nothing.
    pub fn publish_gain(&self, facts: &kouphonic::application::EqGainProjection) {
        let changed = self.gain.borrow_mut().publish(facts);
        if changed {
            self.project();
        }
    }
    #[cfg(test)]
    pub(super) fn gain_formats(&self) -> u64 {
        self.gain.borrow().formats
    }
    pub(super) fn feedback(&self, message: &str) {
        self.change(|editor, _| editor.notice = message.chars().take(512).collect());
    }
    /// I/R supplies already rounded immutable views, never coefficients designed
    /// on this UI callback. A publication cannot mark a profile Applied.
    pub fn inject_graph(
        &self,
        publication: eq_graph::Publication,
    ) -> Result<(), eq_graph::GraphError> {
        // The legacy publication carries no representation/source-binding
        // incarnation. It can publish requested previews, never an actual curve.
        self.inject_graph_checked(publication, None)
    }
    /// The owner must bind these coefficients to the same complete receipt/key
    /// supplied with the current typed successful-write observation.
    pub fn inject_processing_graph(
        &self,
        publication: eq_graph::Publication,
        receipt: &(ProcessingWriteObservation, Arc<DspKey>),
    ) -> Result<(), eq_graph::GraphError> {
        self.inject_graph_checked(publication, Some(receipt))
    }
    fn inject_graph_checked(
        &self,
        publication: eq_graph::Publication,
        receipt: Option<&(ProcessingWriteObservation, Arc<DspKey>)>,
    ) -> Result<(), eq_graph::GraphError> {
        let actual = self.current_processing_graph_key();
        if publication.applied.is_some()
            && (actual.is_none()
                || receipt.is_none_or(|receipt| {
                    !processing_graph_envelope_matches(
                        self.processing_observation
                            .borrow()
                            .as_ref()
                            .and_then(|state| state.0),
                        self.processing_graph_key.borrow().as_deref(),
                        receipt,
                    )
                }))
        {
            self.graph.borrow_mut().withhold_actual();
            self.project();
            return Err(eq_graph::GraphError::Identity);
        }
        let actual = {
            let editor = self.editor.borrow();
            let applied = editor.view().and_then(|v| v.applied.as_ref());
            if let Some((key, response)) = &publication.applied {
                let Some(applied) = applied else {
                    return Err(eq_graph::GraphError::Identity);
                };
                let expected = eq_graph::Intent {
                    shape: eq_graph::Shape {
                        profile: applied.profile.id,
                        enabled: applied.profile.enabled,
                        points: applied.profile.points.clone(),
                    },
                    rate: applied.key.rate,
                    precision: applied.key.precision,
                    draft: false,
                    fallback: false,
                };
                if *key != applied.key
                    || applied.profile.id != key.profile_id
                    || applied.profile.revision != key.profile_revision
                    || !response.validates(&expected, applied.profile.enabled)
                {
                    return Err(eq_graph::GraphError::Identity);
                }
            }
            actual
        };
        self.graph
            .borrow_mut()
            .inject(publication, actual.as_ref())?;
        if let Some(receipt) = receipt {
            self.injected_processing_graph
                .replace(Some(receipt.clone()));
        }
        self.schedule_graph();
        self.project();
        Ok(())
    }
    fn current_processing_graph_key(&self) -> Option<DspKey> {
        let editor = self.editor.borrow();
        let applied = editor.view()?.applied.as_ref()?;
        let actual = self.processing_observation.borrow().as_ref()?.0?;
        let key = self.processing_graph_key.borrow();
        settled_filtered_graph_matches(actual, key.as_deref()?, applied)
            .then(|| applied.key.clone())
    }
    fn injected_processing_graph_is_current(&self) -> bool {
        self.injected_processing_graph
            .borrow()
            .as_ref()
            .is_some_and(|incoming| {
                processing_graph_envelope_matches(
                    self.processing_observation
                        .borrow()
                        .as_ref()
                        .and_then(|state| state.0),
                    self.processing_graph_key.borrow().as_deref(),
                    incoming,
                )
            })
    }
    pub fn graph_intent(&self) -> Option<eq_graph::Intent> {
        self.graph.borrow().intent.clone()
    }
    /// Native presence gates display work independently of the retained editor.
    /// Save/result ownership and the wheel transaction continue while hidden.
    pub(super) fn set_window_active(&self, active: bool) {
        if self.window_active.replace(active) == active {
            return;
        }
        if active {
            self.project();
        } else {
            self.graph_timer.stop();
            self.graph_scheduled.set(false);
            self.graph_request_pending.borrow_mut().take();
            // The existing worker fences its active chunk before returning.
            self.graph.borrow_mut().hide();
            self.notify_graph_visibility(false);
        }
    }
    pub(super) fn graph_exposed(&self) -> bool {
        self.window_active.get() && self.editor.borrow().visible
    }
    /// Visible unchanged owner polls compare borrowed bounded data, avoiding an
    /// Intent/point-list allocation merely to discover there is no update.
    pub(super) fn graph_intent_matches(&self, intent: Option<&eq_graph::Intent>) -> bool {
        self.graph.borrow().intent.as_ref() == intent
    }
    pub(super) fn withhold_graph_actual(&self) {
        let changed = self.graph.borrow_mut().withhold_actual();
        if changed {
            self.project();
        }
    }
    #[cfg(test)]
    pub fn graph_unavailable(
        &self,
        intent: &eq_graph::Intent,
        reason: kouphonic::processing::eq::DspError,
    ) -> Result<(), eq_graph::GraphError> {
        self.graph.borrow_mut().unavailable(intent, reason)?;
        self.project();
        Ok(())
    }
    #[cfg(test)]
    pub fn graph_counters(&self) -> (eq_graph::Counters, u64, u64) {
        let graph = self.graph.borrow();
        (
            graph.counters(),
            graph.main_path_builds,
            graph.selected_path_builds,
        )
    }
    #[cfg(test)]
    pub(super) fn finish_graph_test(&self) {
        self.graph_timer.stop();
        self.graph_scheduled.set(true);
        self.dispatch_graph_request();
        self.graph.borrow_mut().start();
        self.graph.borrow().wait_idle();
        self.graph.borrow_mut().collect();
        self.graph_scheduled.set(false);
        self.project();
    }
    /// Queue-only compiler adapter. Called at most once per display frame with
    /// the latest visible shape; coefficient design must run off the UI thread.
    pub fn on_graph_request(&self, request: impl Fn(eq_graph::Intent) + 'static) {
        self.graph_requester.replace(Some(Rc::new(request)));
        if let Some(intent) = self.graph_intent().filter(|_| self.graph_exposed()) {
            self.graph_request_pending.replace(Some(intent));
            self.schedule_graph();
        }
    }
    /// Actual preview execution is shared with the existing display sampler.
    /// This UI callback enqueues only; P design runs on that same canceled owner.
    pub(super) fn request_graph_preview(&self, intent: eq_graph::Intent) {
        if self.graph.borrow_mut().request_preview(&intent).is_ok() {
            self.schedule_graph();
        }
    }
    fn dispatch_graph_request(&self) {
        if !self.graph_exposed() {
            self.graph_request_pending.borrow_mut().take();
            return;
        }
        let callback = self.graph_requester.borrow().clone();
        if let Some(callback) = callback {
            let pending = self.graph_request_pending.borrow_mut().take();
            if let Some(intent) = pending {
                callback(intent);
            }
        }
    }
    /// Preview owner must cancel/join its bounded active chunk on false. This
    /// notification is separate from shape requests, so hide never enqueues work.
    #[cfg(test)]
    pub fn on_graph_visibility(&self, visibility: impl Fn(bool) + 'static) {
        let callback: GraphVisibility = Rc::new(visibility);
        self.graph_visibility.replace(Some(callback.clone()));
        callback(self.graph_visible.get());
    }
    fn notify_graph_visibility(&self, visible: bool) {
        if self.graph_visible.replace(visible) != visible {
            let callback = self.graph_visibility.borrow().clone();
            if let Some(callback) = callback {
                callback(visible);
            }
        }
    }
    fn schedule_graph(&self) {
        if !self.graph_exposed() {
            return;
        }
        let request = self.graph_request_pending.borrow().is_some()
            && self.graph_requester.borrow().is_some();
        if !(self.graph.borrow().pending() || request) || self.graph_scheduled.replace(true) {
            return;
        }
        let weak = self.view.clone();
        self.graph_timer.start(
            slint::TimerMode::SingleShot,
            Duration::from_millis(16),
            move || {
                if let Some(view) = weak.upgrade() {
                    view.invoke_eq_graph_start();
                }
            },
        );
    }
    /// Retain the last admitted tuple when playback stops. Never query a device
    /// to provide it; no call means the explicit 48 kHz/f32 stopped fallback.
    #[allow(dead_code, reason = "U1 API awaiting coordinator tuple publication")]
    pub fn set_preview_tuple(&self, rate: u32, precision: kouphonic::pcm::Precision) {
        if rate == 0 {
            return;
        }
        *self.preview_tuple.borrow_mut() = Some((rate, precision));
        self.project();
    }
    fn project(&self) {
        let Some(view) = self.view.upgrade() else {
            return;
        };
        let e = self.editor.borrow();
        if e.transaction.is_none() {
            self.wheel_timer.stop();
        }
        if !e.visible {
            self.wheel_timer.stop();
            self.graph_timer.stop();
            self.graph_scheduled.set(false);
            self.graph_request_pending.borrow_mut().take();
            self.graph.borrow_mut().hide();
            drop(e);
            self.notify_graph_visibility(false);
            view.set_eq_visible(false);
            return;
        }
        // Gather immutable projection first. Slint focus callbacks may reenter
        // when properties/models change, so no Editor RefCell borrow may remain.
        let visible = e.visible;
        let available = e.view().is_some();
        let pending = e.pending();
        let processing_observation = *self.processing_observation.borrow();
        let status: SharedString = if processing_observation.is_some() {
            format!(
                "Saved profile: {}",
                e.profile()
                    .map(|profile| profile.name.as_str())
                    .unwrap_or("Unavailable")
            )
            .into()
        } else {
            e.status().into()
        };
        let saved_revision: SharedString = e
            .view()
            .map(|v| v.saved.revision.get().to_string())
            .unwrap_or_default()
            .into();
        let applied_frames: SharedString = e
            .view()
            .and_then(|v| v.applied.as_ref())
            .map(|a| a.accepted_span.span.frames.to_string())
            .unwrap_or_default()
            .into();
        let notice: SharedString = e.notice.as_str().into();
        let draft = e.transaction.as_ref().is_some_and(|t| t.dirty);
        let graph_draft = e.graph_draft();
        let selected: SharedString = e
            .selected
            .map(|p| p.get().to_string())
            .unwrap_or_default()
            .into();
        let effective: SharedString = if processing_observation.is_some() {
            "".into()
        } else {
            e.effective_status().into()
        };
        let gain_status = if let Some((actual, _, _)) = processing_observation {
            match actual.map(ProcessingWriteObservation::phase) {
                Some(ProcessingSpanPhase::SettledNewOnly(ProcessingMode::Bypassed)) => "Optional ReplayGain, both profile preamps and boost suppression are bypassed. Decoder-required gain and app volume/mute remain separate.".into(),
                Some(ProcessingSpanPhase::Transitioning { .. }) => "Processing transition in progress; previous and new processing may both contribute.".into(),
                _ => "Source-specific gain details await a matching processing receipt.".into(),
            }
        } else {
            self.gain.borrow_mut().project(e.view())
        };
        let names = e
            .view()
            .map(|v| {
                v.saved
                    .profiles
                    .as_slice()
                    .iter()
                    .map(|p| SharedString::from(p.name.as_str()))
                    .collect()
            })
            .unwrap_or_default();
        let profile_ids = e
            .view()
            .map(|v| {
                v.saved
                    .profiles
                    .as_slice()
                    .iter()
                    .map(|p| SharedString::from(p.id.get().to_string()))
                    .collect()
            })
            .unwrap_or_default();
        let profile_index = e
            .view()
            .and_then(|v| {
                v.saved
                    .profiles
                    .as_slice()
                    .iter()
                    .position(|p| p.id == v.saved.active_profile_id)
            })
            .unwrap_or(0) as i32;
        let enabled = e.profile().is_some_and(|p| p.enabled);
        let processing_bypassed = e.view().is_some_and(|view| view.saved.processing_bypassed);
        let processing_edit_available = self.processing_available.get()
            && self.processing_submit.borrow().is_some()
            && e.editable()
            && e.transaction.is_none()
            && !e.pending();
        let processing_status = e
            .view()
            .map(|view| {
                let (actual, operation, reason) =
                    processing_observation.unwrap_or((None, None, None));
                let mut status = processing_status(&view.saved, actual, operation, reason);
                if self.processing_submitted.get() {
                    status.push_str(" Save pending; live acceptance is pending.");
                }
                status
            })
            .unwrap_or_default();
        let suppression = e.profile().is_some_and(|p| p.suppress_boosts);
        let target_index = i32::from(
            e.profile()
                .is_some_and(|p| p.target_loudness == TargetLoudness::Minus23Lufs),
        );
        let mode_index = match e.profile().map(|p| p.rg_mode).unwrap_or_default() {
            ReplayGainMode::Track => 0,
            ReplayGainMode::Album => 1,
            ReplayGainMode::TrackFallbackAlbum => 2,
            ReplayGainMode::AlbumFallbackTrack => 3,
            ReplayGainMode::Disabled => 4,
        };
        let tuple = *self.preview_tuple.borrow();
        let graph_intent = make_graph_intent(&e, tuple);
        let actual_graph_key =
            e.view()
                .and_then(|view| view.applied.as_ref())
                .and_then(|applied| {
                    let actual = processing_observation?.0?;
                    let key = self.processing_graph_key.borrow();
                    settled_filtered_graph_matches(actual, key.as_deref()?, applied)
                        .then(|| applied.key.clone())
                });
        if actual_graph_key.is_none() || !self.injected_processing_graph_is_current() {
            self.graph.borrow_mut().withhold_actual();
        }
        let graph_request = graph_intent
            .clone()
            .filter(|_| self.window_active.get())
            .is_some_and(|intent| self.graph.borrow_mut().sync(intent, actual_graph_key));
        let graph_projection = self.graph.borrow_mut().projection(e.selected);
        let graph_range = graph_projection.range;
        let rate = tuple.map(|(rate, _)| rate);
        let nyquist_x = (((f64::from(rate.unwrap_or(48000)) / 2.).max(20.) / 20.).ln()
            / (20000_f64 / 20.).ln())
        .clamp(0., 1.) as f32;
        // Resolve preview coordinates once per committed row. Overlap and
        // Nyquist annotations must use the same draft/in-flight fallback as markers.
        let rows: Vec<_> = e
            .rows()
            .into_iter()
            .map(|point| {
                let frequency = e
                    .preview_scalar(Field::Point(point.id, PointField::Frequency))
                    .unwrap_or(point.frequency_hz.get());
                let gain = e
                    .preview_scalar(Field::Point(point.id, PointField::Gain))
                    .unwrap_or(point.gain_db.get());
                (point, frequency, gain)
            })
            .collect();
        let data = rows
            .iter()
            .map(|(p, frequency, gain)| {
                let (x, y) = marker(*frequency, *gain);
                let overlap = rows
                    .iter()
                    .filter(|(_, other_frequency, other_gain)| {
                        frequency == other_frequency && gain == other_gain
                    })
                    .count() as i32;
                EqPointRow {
                    frequency_edit_available: e
                        .can_begin(Field::Point(p.id, PointField::Frequency)),
                    gain_edit_available: e.can_begin(Field::Point(p.id, PointField::Gain)),
                    q_edit_available: e.can_begin(Field::Point(p.id, PointField::Q)),
                    id: p.id.get().to_string().into(),
                    frequency_invalid: field_invalid(&e, Field::Point(p.id, PointField::Frequency)),
                    gain_invalid: field_invalid(&e, Field::Point(p.id, PointField::Gain)),
                    q_invalid: field_invalid(&e, Field::Point(p.id, PointField::Q)),
                    frequency: e
                        .display_text(Field::Point(p.id, PointField::Frequency))
                        .into(),
                    gain: e.display_text(Field::Point(p.id, PointField::Gain)).into(),
                    q: e.display_text(Field::Point(p.id, PointField::Q)).into(),
                    x: x as f32,
                    y: graph_range.y(24. - y * 48.) as f32,
                    selected: e.selected == Some(p.id),
                    overlap,
                    reason: if *frequency >= f64::from(rate.unwrap_or(48000)) / 2. {
                        "Inactive: at or above preview Nyquist frequency".into()
                    } else {
                        "".into()
                    },
                }
            })
            .collect();

        let scalars = (0..5)
            .map(|index| {
                let field = field(
                    &e.selected.map(|p| p.get().to_string()).unwrap_or_default(),
                    index,
                );
                let scalar = field
                    .and_then(|f| e.preview_scalar(f))
                    .unwrap_or(if index == 2 {
                        1000.
                    } else if index == 4 {
                        1.
                    } else {
                        0.
                    });
                let (minimum, maximum, step, log) = field
                    .unwrap_or(Field::Point(
                        PointId::new(1).expect("literal"),
                        if index == 2 {
                            PointField::Frequency
                        } else if index == 4 {
                            PointField::Q
                        } else {
                            PointField::Gain
                        },
                    ))
                    .limits();
                let position = if log {
                    (scalar / minimum).ln() / (maximum / minimum).ln()
                } else {
                    (scalar - minimum) / (maximum - minimum)
                };
                EqScalarView {
                    interactive: e.editable(),
                    edit_available: field.is_some_and(|field| e.can_begin(field)),
                    text: field.map(|f| e.display_text(f)).unwrap_or_default().into(),
                    scalar: scalar as f32,
                    position: position as f32,
                    minimum: minimum as f32,
                    maximum: maximum as f32,
                    step: step as f32,
                    invalid: field.is_some_and(|f| {
                        e.transaction
                            .as_ref()
                            .is_some_and(|t| t.field == f && t.value.is_none())
                    }),
                }
            })
            .collect();

        let (dialog, name, profile, copy_current) = match &e.dialog {
            Some(Dialog::Edit { profile, name }) => (1, name.as_str(), Some(*profile), false),
            Some(Dialog::Delete { profile }) => (2, "", Some(*profile), false),
            Some(Dialog::New {
                source,
                name,
                copy_current,
                ..
            }) => (3, name.as_str(), Some(*source), *copy_current),
            None => (0, "", None, false),
        };
        let dialog_name: SharedString = name.into();
        let dialog_profile: SharedString = e
            .view()
            .and_then(|v| {
                v.saved
                    .profiles
                    .as_slice()
                    .iter()
                    .find(|p| Some(p.id) == profile)
            })
            .map(|p| p.name.as_str())
            .unwrap_or("")
            .into();
        drop(e);
        self.notify_graph_visibility(self.window_active.get());
        view.set_eq_available(available);
        view.set_eq_pending(pending);
        view.set_eq_status(status);
        view.set_eq_saved_revision(saved_revision);
        view.set_eq_applied_frames(applied_frames);
        if view.get_eq_notice() != notice {
            if !notice.is_empty() && notice != "Saving editor operation…" {
                let severity = if notice == "Edit cancelled." { Severity::Info } else { Severity::Error };
                setting_result(&view, NoticeOwner::EqualizerEdit, severity, notice.as_str());
            }
            view.set_eq_notice(notice);
        }
        view.set_eq_draft(draft);
        view.set_eq_graph_draft(graph_draft);
        view.set_eq_selected_id(selected);
        view.set_eq_effective_status(effective);
        view.set_eq_gain_status(gain_status);
        update_model(&self.names, names);
        update_model(&self.profile_ids, profile_ids);
        view.set_eq_profile_index(profile_index);
        view.set_eq_enabled(enabled);
        view.set_eq_processing_bypassed(processing_bypassed);
        view.set_eq_processing_edit_available(processing_edit_available);
        view.set_eq_processing_status(processing_status.into());
        view.set_eq_suppression(suppression);
        view.set_eq_target_index(target_index);
        view.set_eq_mode_index(mode_index);
        update_model(&self.points, data);
        update_model(&self.scalars, scalars);
        view.set_eq_dialog_name(dialog_name);
        view.set_eq_dialog_profile(dialog_profile);
        view.set_eq_dialog_copy_current(copy_current);
        view.set_eq_dialog(dialog);
        view.set_eq_graph_status(graph_projection.status);
        view.set_eq_composite_path(graph_projection.main);
        view.set_eq_disabled_preview_path(graph_projection.disabled_preview);
        view.set_eq_selected_path(graph_projection.selected);
        view.set_eq_actual_path(graph_projection.actual);
        view.set_eq_zero_y(graph_projection.zero);
        update_model(&self.graph_ticks, graph_projection.ticks);
        view.set_eq_nyquist_x(nyquist_x);
        view.set_eq_visible(visible);
        // A queued request is still undelivered. Rebase its cosmetic labels to
        // this frame's full Intent even when matching retained geometry needs
        // no new request; never enqueue another request after dispatch.
        if graph_request || self.graph_request_pending.borrow().is_some() {
            self.graph_request_pending.replace(graph_intent);
        }
        self.schedule_graph();
    }
}

impl Drop for Binding {
    fn drop(&mut self) {
        self.wheel_timer.stop();
        self.graph_timer.stop();
        self.graph_request_pending.get_mut().take();
        self.graph.get_mut().hide();
        if self.graph_visible.get()
            && let Some(callback) = self.graph_visibility.get_mut().take()
        {
            callback(false);
        }
    }
}

#[cfg(test)]
#[path = "../../dev/tests/eq_hidden_scheduling.rs"]
mod hidden_scheduling_tests;

fn update_model<T: Clone + PartialEq + 'static>(model: &VecModel<T>, values: Vec<T>) {
    while model.row_count() > values.len() {
        model.remove(model.row_count() - 1);
    }
    for (i, value) in values.into_iter().enumerate() {
        if i == model.row_count() {
            model.push(value);
        } else if model.row_data(i).as_ref() != Some(&value) {
            model.set_row_data(i, value);
        }
    }
}

fn processing_mode_label(mode: ProcessingMode) -> &'static str {
    match mode {
        ProcessingMode::Bypassed => "optional processing bypassed",
        ProcessingMode::ScalarOnly => "scalar processing only; EQ inactive",
        ProcessingMode::Filtered => "EQ and scalar processing",
    }
}
fn settled_filtered_graph_matches(
    actual: ProcessingWriteObservation,
    key: &DspKey,
    applied: &AppliedProfileSnapshot,
) -> bool {
    let content = actual.content();
    actual.phase() == ProcessingSpanPhase::SettledNewOnly(ProcessingMode::Filtered)
        && !actual.intent().bypassed()
        && key.document_revision == actual.intent().stamp().document
        && key.profile_id == actual.intent().stamp().profile
        && key.profile_revision == actual.intent().stamp().profile_revision
        && key.dsp_revision == actual.intent().stamp().revision
        && key == &applied.key
        && key.identity == content.identity()
        && actual.intent().matches_profile(&applied.profile)
        && applied.accepted_span.matches(key)
        && applied.accepted_span.output_epoch == content.transaction().output_epoch()
        && applied.accepted_span.span == content.content_output()
}
fn processing_graph_envelope_matches(
    actual: Option<ProcessingWriteObservation>,
    key: Option<&DspKey>,
    incoming: &(ProcessingWriteObservation, Arc<DspKey>),
) -> bool {
    actual == Some(incoming.0) && key == Some(incoming.1.as_ref())
}
fn processing_status(
    saved: &EqDocument,
    actual: Option<ProcessingWriteObservation>,
    operation: Option<ProcessingOperationObservation>,
    filter_reason: Option<FilterInfeasibilityReason>,
) -> String {
    let mut text = format!(
        "Saved bypass: {}. ",
        if saved.processing_bypassed {
            "on"
        } else {
            "off"
        }
    );
    match actual {
        Some(actual) => {
            match actual.phase() {
                ProcessingSpanPhase::Transitioning { from, to } => text.push_str(&format!(
                    "Actual processing is transitioning from {} to {}",
                    processing_mode_label(from),
                    processing_mode_label(to)
                )),
                ProcessingSpanPhase::SettledNewOnly(mode) => text.push_str(&format!(
                    "Actual processing: {}",
                    processing_mode_label(mode)
                )),
            }
            text.push_str(&format!(
                " (successful content write, document {}). ",
                actual.intent().stamp().document.get()
            ));
            if actual.phase().target() == ProcessingMode::ScalarOnly
                && let Some(reason) = filter_reason
            {
                let reason = match reason {
                    FilterInfeasibilityReason::RoundedCoefficients => {
                        "rounded EQ coefficients are infeasible"
                    }
                    FilterInfeasibilityReason::RoundedStability => "rounded EQ stability is infeasible",
                    FilterInfeasibilityReason::BoundCertificate => "EQ state bounds are infeasible",
                    FilterInfeasibilityReason::RetainedCapacity { .. } => {
                        "EQ exceeds the admitted retained capacity"
                    }
                    FilterInfeasibilityReason::SustainedWork { .. } => {
                        "EQ exceeds the adopted sustained-work policy"
                    }
                };
                text.push_str(&format!("EQ inactive because {reason}. "));
            }
        }
        None => text.push_str("Actual processing has no successful content-write receipt. "),
    }
    if let Some(operation) = operation {
        let phase = match operation.phase {
            ProcessingOperationPhase::WaitingForDurable => "Save pending",
            ProcessingOperationPhase::PendingUnsent { reason, .. } => match reason {
                ProcessingPendingReason::CompilerBusy => "Pending compiler availability",
                ProcessingPendingReason::ReceiptCapacity => "Pending receipt capacity",
                ProcessingPendingReason::RetiringOwners => "Pending original owner retirement",
                ProcessingPendingReason::TransitionInProgress => "Pending the active transition",
                ProcessingPendingReason::SourceCoherence => "Pending current source facts",
                ProcessingPendingReason::PendingForSuccessor => "Pending successor source facts",
                ProcessingPendingReason::RepresentationCutover => "Pending representation cutover",
                ProcessingPendingReason::PublicationCapacity => "Pending publication capacity",
                ProcessingPendingReason::PausedUntilExplicitResume => "Pending explicit Resume",
                ProcessingPendingReason::SeekInProgress => "Pending seek completion",
            },
            ProcessingOperationPhase::Preparing(_) => "Preparing processing",
            ProcessingOperationPhase::Reserved(_) => "Reserved; live acceptance pending",
            ProcessingOperationPhase::CommittedAwaitingPublication => {
                "Committed; publication pending"
            }
            ProcessingOperationPhase::AwaitingCutover => "Pending exact representation cutover",
            ProcessingOperationPhase::AwaitingWrite => "Pending a successful content write",
            ProcessingOperationPhase::Applied => {
                "Operation completion reported; actual mode is shown separately"
            }
            ProcessingOperationPhase::RefusedDeferred => {
                "Live request refused; Saved remains available for a qualified explicit start"
            }
            ProcessingOperationPhase::SupersededRetiring => {
                "Superseded; original owners are retiring"
            }
            ProcessingOperationPhase::Interrupted => "Processing request interrupted",
            ProcessingOperationPhase::Unknown => "Processing outcome unresolved",
        };
        text.push_str(&format!("{phase} (document {}).", operation.document.get()));
    }
    text.trim_end().to_owned()
}

#[cfg(test)]
#[path = "../../dev/tests/processing_bypass_ui_20261102.rs"]
mod processing_bypass_tests;

#[cfg(test)]
#[path = "../../dev/tests/eq_u_resource_controls_20261023.rs"]
mod resource_controls;

fn token_id(value: &str) -> Option<OperationToken> {
    value
        .parse::<u64>()
        .ok()
        .and_then(|v| OperationToken::new(v).ok())
}
fn point_id(value: &str) -> Option<PointId> {
    value.parse::<u64>().ok().and_then(|v| PointId::new(v).ok())
}
fn field(id: &str, index: i32) -> Option<Field> {
    match index {
        0 => Some(Field::Preamp(PreampBranch::Applied)),
        1 => Some(Field::Preamp(PreampBranch::WithoutGain)),
        2 => Some(Field::Point(point_id(id)?, PointField::Frequency)),
        3 => Some(Field::Point(point_id(id)?, PointField::Gain)),
        4 => Some(Field::Point(point_id(id)?, PointField::Q)),
        _ => None,
    }
}
fn marker(hz: f64, gain: f64) -> (f64, f64) {
    ((hz / 20.).ln() / (20000_f64 / 20.).ln(), (24. - gain) / 48.)
}
fn handle_action(
    e: &mut Editor,
    submit: &mut (impl FnMut(ProfileOperation) -> Admission + ?Sized),
    kind: i32,
    value: &str,
) {
    if kind == 13 {
        e.cancel_dialog();
        return;
    }
    if (kind == 10 && matches!(e.dialog, Some(Dialog::Edit { .. })))
        || (kind == 12 && matches!(e.dialog, Some(Dialog::Delete { .. })))
    {
        e.accept_dialog(submit);
        return;
    }
    if !e.editable() {
        return;
    }
    let Some(profile) = e.profile().map(|p| p.id) else {
        return;
    };
    let action = match kind {
        // Accessible ComboBox value requests carry exact unique saved names.
        // Resolve against canonical bounded data, never a mutable widget index.
        14 => e
            .view()
            .and_then(|v| {
                v.saved
                    .profiles
                    .as_slice()
                    .iter()
                    .find(|p| p.name.as_str() == value && p.id != profile)
            })
            .map(|p| ProfileAction::Select { profile: p.id }),
        0 => value
            .parse::<u64>()
            .ok()
            .and_then(|id| ProfileId::new(id).ok())
            .filter(|id| {
                e.view()
                    .is_some_and(|v| v.saved.profiles.as_slice().iter().any(|p| p.id == *id))
            })
            .map(|profile| ProfileAction::Select { profile }),
        1 => {
            e.navigate(Navigation::EditDialog, submit);
            return;
        }
        2 => {
            e.navigate(Navigation::DeleteDialog, submit);
            return;
        }
        3 => {
            e.navigate(Navigation::NewDialog, submit);
            return;
        }
        4 => Some(ProfileAction::SetEqEnabled {
            profile,
            enabled: value == "true",
        }),
        5 => [
            ReplayGainMode::Track,
            ReplayGainMode::Album,
            ReplayGainMode::TrackFallbackAlbum,
            ReplayGainMode::AlbumFallbackTrack,
            ReplayGainMode::Disabled,
        ]
        .get(value.parse::<usize>().unwrap_or(usize::MAX))
        .copied()
        .map(|mode| ProfileAction::SetReplayGainMode { profile, mode }),
        6 => match value {
            "0" => Some(ProfileAction::SetTargetLoudness {
                profile,
                target: TargetLoudness::Minus18Lufs,
            }),
            "1" => Some(ProfileAction::SetTargetLoudness {
                profile,
                target: TargetLoudness::Minus23Lufs,
            }),
            _ => None,
        },
        7 => Some(ProfileAction::SetSuppression {
            profile,
            enabled: value == "true",
        }),
        8 => Some(ProfileAction::AddPoint { profile }),
        9 => point_id(value).map(|point| ProfileAction::DeletePoint { profile, point }),
        _ => None,
    };
    if let Some(action) = action {
        e.navigate(Navigation::Action(action), submit);
    }
}

fn make_graph_intent(
    editor: &Editor,
    tuple: Option<(u32, kouphonic::pcm::Precision)>,
) -> Option<eq_graph::Intent> {
    let profile = editor.profile()?;
    let mut points = profile
        .points
        .as_slice()
        .iter()
        .map(|p| EqPoint {
            id: p.id,
            frequency_hz: FrequencyHz::new(
                editor
                    .preview_scalar(Field::Point(p.id, PointField::Frequency))
                    .unwrap_or(p.frequency_hz.get()),
            )
            .expect("checked editor frequency"),
            gain_db: PointGainDb::new(
                editor
                    .preview_scalar(Field::Point(p.id, PointField::Gain))
                    .unwrap_or(p.gain_db.get()),
            )
            .expect("checked editor gain"),
            q: QualityFactor::new(
                editor
                    .preview_scalar(Field::Point(p.id, PointField::Q))
                    .unwrap_or(p.q.get()),
            )
            .expect("checked editor Q"),
        })
        .collect::<Vec<_>>();
    points.sort_by(|a, b| a.frequency_hz.get().total_cmp(&b.frequency_hz.get()));
    let (rate, precision) = tuple.unwrap_or((48000, kouphonic::pcm::Precision::F32));
    Some(eq_graph::Intent {
        shape: eq_graph::Shape {
            profile: profile.id,
            enabled: profile.enabled
                && !editor
                    .view()
                    .is_some_and(|view| view.saved.processing_bypassed),
            points: BoundedVec::new(points).expect("canonical bounded points"),
        },
        rate,
        precision,
        draft: editor.graph_draft(),
        fallback: tuple.is_none(),
    })
}

fn field_invalid(editor: &Editor, field: Field) -> bool {
    editor
        .transaction
        .as_ref()
        .is_some_and(|t| t.field == field && t.value.is_none())
}
