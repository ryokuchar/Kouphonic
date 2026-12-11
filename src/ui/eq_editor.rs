// GPL-3.0-only. Transient editor state. Never saves, compiles, or opens a device.
use kouphonic::eq_contract::*;

pub const MAX_EDIT_BYTES: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Point(PointId, PointField),
    Preamp(PreampBranch),
}
impl Field {
    fn validate(self, value: f64) -> Result<f64, ContractError> {
        match self {
            Self::Point(_, PointField::Frequency) => FrequencyHz::new(value).map(FrequencyHz::get),
            Self::Point(_, PointField::Gain) => PointGainDb::new(value).map(PointGainDb::get),
            Self::Point(_, PointField::Q) => QualityFactor::new(value).map(QualityFactor::get),
            Self::Preamp(_) => PreampDb::new(value).map(PreampDb::get),
        }
    }
    pub fn limits(self) -> (f64, f64, f64, bool) {
        match self {
            Self::Point(_, PointField::Frequency) => (20., 20000., 1., true),
            Self::Point(_, PointField::Q) => (0.1, 20., 0.01, true),
            _ => (-24., 24., 0.1, false),
        }
    }
}

/// Immutable owner publication. Construct from durable settings and actual DSP
/// receipts; editor drafts must never be passed back as saved publications.
#[derive(Clone, Debug)]
pub struct EditorViewModel {
    pub saved: EqDocument,
    pub dsp: Option<DspReply>,
    pub applied: Option<AppliedProfileSnapshot>,
    /// I's canonical Saved live-refusal/start status, never an Applied receipt.
    pub deferred: Option<DeferredEqStatus>,
    /// Coordinator-formatted gain/provenance details. UI retains at most 1024 bytes.
    pub effective_status: String,
}

#[derive(Clone, Debug, PartialEq)]
#[allow(
    dead_code,
    reason = "U1 admission outcomes awaiting coordinator wiring"
)]
pub enum Admission {
    Accepted,
    Busy,
    Rejected,
    Unavailable,
}

#[derive(Clone, Debug)]
pub struct Transaction {
    pub profile: ProfileId,
    pub field: Field,
    pub base_revision: DocumentRevision,
    pub token: OperationToken,
    pub original: f64,
    pub text: String,
    pub dirty: bool,
    pub value: Option<f64>,
    pub text_input: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Navigation {
    Action(ProfileAction),
    EditDialog,
    NewDialog,
    DeleteDialog,
    Close,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Dialog {
    Edit {
        profile: ProfileId,
        name: String,
    },
    Delete {
        profile: ProfileId,
    },
    New {
        source: ProfileId,
        source_revision: ProfileRevision,
        name: String,
        copy_current: bool,
    },
}

/// One draft, one pending structural/navigation intent, and one UI operation.
/// Scalar saves permit one newer local draft; only an exact own ACK can advance
/// its base and submit a completed gesture. There is no operation queue.
/// This is deliberately narrower than the aggregate four-owner operation cap.
pub struct Editor {
    pub visible: bool,
    pub selected: Option<PointId>,
    pub dialog: Option<Dialog>,
    pub notice: String,
    view: Option<EditorViewModel>,
    pub transaction: Option<Transaction>,
    in_flight: Option<(ProfileOperation, Option<Transaction>)>,
    completion_waiting: Option<OperationToken>,
    uncertain: bool,
    navigation: Option<Navigation>,
    next_token: Option<OperationToken>,
    select_added: Option<(ProfileId, PointId)>,
    name_overflow: bool,
}
impl Editor {
    /// Integration reserves a monotonically fresh token stream for this binding.
    /// Do not recreate a binding with a previously issued first token.
    pub fn new(first_token: OperationToken) -> Self {
        Self {
            visible: false,
            selected: None,
            dialog: None,
            notice: String::new(),
            view: None,
            transaction: None,
            in_flight: None,
            completion_waiting: None,
            uncertain: false,
            navigation: None,
            next_token: Some(first_token),
            select_added: None,
            name_overflow: false,
        }
    }
    pub fn view(&self) -> Option<&EditorViewModel> {
        self.view.as_ref()
    }
    pub fn profile(&self) -> Option<&EqProfile> {
        let saved = &self.view.as_ref()?.saved;
        saved
            .profiles
            .as_slice()
            .iter()
            .find(|p| p.id == saved.active_profile_id)
    }
    pub fn pending(&self) -> bool {
        self.in_flight.is_some()
    }
    pub fn editable(&self) -> bool {
        self.view.is_some()
            && self.dialog.is_none()
            && self.navigation.is_none()
            && !self.uncertain
            && !self.in_flight.as_ref().is_some_and(|(_, t)| t.is_none())
    }
    /// Eligibility for a canonical projected field is independent of disabled
    /// styling. begin() still authenticates its identity and allocates a token.
    /// A second completed local field must survive focus/input in a third one.
    pub fn can_begin(&self, field: Field) -> bool {
        self.editable()
            && self
                .transaction
                .as_ref()
                .is_none_or(|t| t.field == field || (t.text_input && !t.dirty))
    }
    pub fn open(&mut self) {
        self.visible = true;
    }
    fn allocate(&mut self) -> Result<OperationToken, ContractError> {
        let token = self.next_token.ok_or(ContractError::Identity)?;
        self.next_token = token
            .get()
            .checked_add(1)
            .and_then(|n| OperationToken::new(n).ok());
        Ok(token)
    }
    pub fn scalar(&self, field: Field) -> Option<f64> {
        let p = self.profile()?;
        match field {
            Field::Preamp(PreampBranch::Applied) => Some(p.preamp_applied_db.get()),
            Field::Preamp(PreampBranch::WithoutGain) => Some(p.preamp_without_db.get()),
            Field::Point(id, kind) => {
                p.points
                    .as_slice()
                    .iter()
                    .find(|p| p.id == id)
                    .map(|p| match kind {
                        PointField::Frequency => p.frequency_hz.get(),
                        PointField::Gain => p.gain_db.get(),
                        PointField::Q => p.q.get(),
                    })
            }
        }
    }
    pub fn display_text(&self, field: Field) -> String {
        if let Some(t) = self.transaction.as_ref().filter(|t| t.field == field) {
            return t.text.clone();
        }
        if let Some((_, Some(t))) = self
            .in_flight
            .as_ref()
            .filter(|(_, t)| t.as_ref().is_some_and(|t| t.field == field))
        {
            return t
                .value
                .map(present_number)
                .unwrap_or_else(|| t.text.clone());
        }
        self.scalar(field).map(present_number).unwrap_or_default()
    }
    pub fn preview_scalar(&self, field: Field) -> Option<f64> {
        self.transaction
            .as_ref()
            .filter(|t| t.field == field)
            .and_then(|t| t.value)
            .or_else(|| {
                self.in_flight
                    .as_ref()
                    .and_then(|(_, t)| t.as_ref())
                    .filter(|t| t.field == field)
                    .and_then(|t| t.value)
            })
            .or_else(|| self.scalar(field))
    }
    pub fn graph_draft(&self) -> bool {
        self.transaction
            .iter()
            .chain(self.in_flight.as_ref().and_then(|(_, t)| t.as_ref()))
            .any(|t| matches!(t.field, Field::Point(..)) && t.dirty)
    }
    pub fn begin(&mut self, field: Field) -> Result<OperationToken, ContractError> {
        if !self.can_begin(field) {
            return Err(ContractError::Identity);
        }
        if let Some(t) = self.transaction.as_ref().filter(|t| t.field == field) {
            return Ok(t.token);
        }
        let original = self.preview_scalar(field).ok_or(ContractError::Identity)?;
        let p = self.profile().ok_or(ContractError::Identity)?.id;
        let revision = self
            .view
            .as_ref()
            .ok_or(ContractError::Identity)?
            .saved
            .revision;
        let token = self.allocate()?;
        if let Field::Point(id, _) = field {
            self.selected = Some(id);
        }
        self.transaction = Some(Transaction {
            profile: p,
            field,
            base_revision: revision,
            token,
            original,
            // Clean compact presentation is never parsed back into the value.
            text: present_number(original),
            dirty: false,
            value: Some(original),
            text_input: true,
        });
        self.completion_waiting = None;
        Ok(token)
    }
    pub fn edit_text(&mut self, token: OperationToken, text: &str) {
        if self.uncertain {
            return;
        }
        let Some(t) = self.transaction.as_mut().filter(|t| t.token == token) else {
            return;
        };
        self.completion_waiting = None;
        t.text_input = true;
        t.dirty = text != t.original.to_string();
        // Bound invalid input as well as valid decimal storage. Never parse a
        // truncated value as if it were the user's full input.
        let mut end = text.len().min(MAX_EDIT_BYTES);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        t.text = text[..end].into();
        t.value = if text.len() > MAX_EDIT_BYTES {
            None
        } else {
            parse_decimal(text).and_then(|v| t.field.validate(v).ok())
        };
        // Draft validation decorates the field. Notify only on a rejected commit.
        self.notice = if self.in_flight.is_some() {
            "Saving editor operation…".into()
        } else {
            String::new()
        };
    }
    /// Position is normalized for log controls. Quantization happens only for
    /// actual slider input, never on focus or authoritative f64 projection.
    pub fn slider(&mut self, token: OperationToken, position: f64) {
        let Some(t) = self.transaction.as_ref().filter(|t| t.token == token) else {
            return;
        };
        if !position.is_finite() {
            return;
        }
        let (lo, hi, step, log) = t.field.limits();
        let x = position.clamp(0., 1.);
        let raw = if log {
            lo * (hi / lo).powf(x)
        } else {
            lo + (hi - lo) * x
        };
        let value = ((raw / step).round() * step).clamp(lo, hi);
        self.generated_value(token, value);
    }
    pub fn step(&mut self, token: OperationToken, steps: i32) {
        let Some(t) = self.transaction.as_ref().filter(|t| t.token == token) else {
            return;
        };
        let (lo, hi, step, _) = t.field.limits();
        let value = (t.value.unwrap_or(t.original) + f64::from(steps) * step).clamp(lo, hi);
        self.generated_value(token, value);
    }
    fn generated_value(&mut self, token: OperationToken, value: f64) {
        if self.uncertain {
            return;
        }
        let Some(t) = self.transaction.as_mut().filter(|t| t.token == token) else {
            return;
        };
        self.completion_waiting = None;
        t.text_input = false;
        // Gesture arithmetic retains finer legitimate offsets. Presentation is
        // independent of the exact candidate and never a format/parse save.
        t.value = Some(value);
        t.text = present_number(value);
        t.dirty = value != t.original;
        self.notice = if self.pending() {
            "Saving editor operation…".into()
        } else {
            String::new()
        };
    }
    pub fn cancel(&mut self, token: OperationToken) {
        if self.transaction.as_ref().is_some_and(|t| t.token == token) {
            self.transaction = None;
            self.completion_waiting = None;
            self.navigation = None;
            self.notice = "Edit cancelled.".into();
        }
    }
    #[cfg(test)]
    pub fn escape(&mut self) {
        if self.dialog.is_some() {
            self.cancel_dialog();
            return;
        }
        if let Some(t) = &self.transaction {
            self.cancel(t.token);
        } else {
            self.visible = false;
        }
    }
    pub fn complete(
        &mut self,
        token: OperationToken,
        submit: &mut (impl FnMut(ProfileOperation) -> Admission + ?Sized),
    ) {
        if self.uncertain {
            return;
        }
        let Some(t) = self
            .transaction
            .as_ref()
            .filter(|t| t.token == token)
            .cloned()
        else {
            return;
        };
        if !t.dirty || t.value == Some(t.original) {
            self.transaction = None;
            self.completion_waiting = None;
            return;
        }
        let Some(value) = t.value else {
            self.notice = "Enter a complete finite decimal within the field range.".into();
            return;
        };
        if self.pending() {
            self.completion_waiting = Some(token);
            return;
        }
        self.completion_waiting = None;
        let action = match t.field {
            Field::Point(point, field) => ProfileAction::SetPoint {
                profile: t.profile,
                point,
                field,
                value,
            },
            Field::Preamp(branch) => ProfileAction::SetPreamp {
                profile: t.profile,
                branch,
                value: PreampDb::new(value).expect("validated preamp"),
            },
        };
        let operation = ProfileOperation {
            token,
            base_document_revision: t.base_revision,
            action,
        };
        // Retain exact request ownership before invoking synchronous admission.
        // Rejection below releases only this known-unsubmitted reservation.
        self.in_flight = Some((operation.clone(), Some(t)));
        match submit(operation) {
            Admission::Accepted => {
                self.transaction = None;
                self.notice = "Saving editor operation…".into();
            }
            Admission::Busy => {
                self.in_flight = None;
                self.notice = "Busy; draft retained. Retry when the owner is ready.".into()
            }
            Admission::Rejected => {
                self.in_flight = None;
                self.notice = "Operation rejected; correction draft retained.".into()
            }
            Admission::Unavailable => {
                self.in_flight = None;
                self.notice = "Application EQ integration unavailable; draft retained.".into()
            }
        }
    }
    pub fn blur(
        &mut self,
        token: OperationToken,
        submit: &mut (impl FnMut(ProfileOperation) -> Admission + ?Sized),
    ) {
        if self.uncertain {
            return;
        }
        if self
            .transaction
            .as_ref()
            .is_some_and(|t| t.token == token && !t.text_input)
        {
            self.complete(token, submit);
        }
    }
    /// A separate explicit action discards only unfinished numeric text.
    /// Submitted operations and their uncertainty/readback remain owned.
    pub fn discard_text(&mut self) {
        if self
            .transaction
            .as_ref()
            .is_some_and(|t| t.text_input && self.completion_waiting != Some(t.token))
        {
            self.transaction = None;
            self.completion_waiting = None;
            self.notice.clear();
        }
    }
    pub fn begin_gesture(&mut self, field: Field) -> Result<OperationToken, ContractError> {
        self.discard_text();
        let token = self.begin(field)?;
        if let Some(t) = &mut self.transaction {
            t.text_input = false;
        }
        Ok(token)
    }
    /// All popup close, choice, and modal paths go through this one draft resolver.
    pub fn navigate(
        &mut self,
        next: Navigation,
        submit: &mut (impl FnMut(ProfileOperation) -> Admission + ?Sized),
    ) {
        if self.dialog.is_some() && next == Navigation::Close {
            return;
        }
        self.navigation = Some(next);
        self.discard_text();
        if let Some(t) = &self.transaction {
            self.blur(t.token, submit);
        }
        self.resume_navigation(submit);
    }
    fn resume_navigation(
        &mut self,
        submit: &mut (impl FnMut(ProfileOperation) -> Admission + ?Sized),
    ) {
        if self.transaction.is_some() || self.pending() {
            return;
        }
        let Some(next) = self.navigation.take() else {
            return;
        };
        match next {
            Navigation::Close => {
                self.dialog = None;
                self.visible = false;
            }
            Navigation::EditDialog => {
                self.name_overflow = false;
                if let Some(p) = self.profile() {
                    self.dialog = Some(Dialog::Edit {
                        profile: p.id,
                        name: p.name.as_str().into(),
                    });
                    self.notice.clear();
                }
            }
            Navigation::NewDialog => {
                self.name_overflow = false;
                if let (Some(p), Some(view)) = (self.profile(), self.view()) {
                    if view.saved.profiles.as_slice().len() == MAX_PROFILES {
                        self.notice = "Maximum 8 profiles reached.".into();
                    } else {
                        self.dialog = Some(Dialog::New {
                            source: p.id,
                            source_revision: p.revision,
                            name: view.saved.available_name().as_str().into(),
                            copy_current: false,
                        });
                        self.notice.clear();
                    }
                }
            }
            Navigation::DeleteDialog => {
                if self
                    .view
                    .as_ref()
                    .is_some_and(|v| v.saved.profiles.as_slice().len() > 1)
                {
                    if let Some(p) = self.profile() {
                        self.dialog = Some(Dialog::Delete { profile: p.id });
                        self.notice.clear();
                    }
                } else {
                    self.notice = "The last profile cannot be deleted.".into();
                }
            }
            Navigation::Action(action) => self.submit_action(action, submit),
        }
    }
    fn submit_action(
        &mut self,
        action: ProfileAction,
        submit: &mut (impl FnMut(ProfileOperation) -> Admission + ?Sized),
    ) {
        let Some(view) = &self.view else {
            self.notice = "Application EQ integration unavailable.".into();
            return;
        };
        let revision = view.saved.revision;
        if matches!(
            action,
            ProfileAction::New | ProfileAction::NewNamed { .. } | ProfileAction::Duplicate { .. }
        ) && view.saved.profiles.as_slice().len() == MAX_PROFILES
        {
            self.notice = "Maximum 8 profiles reached.".into();
            return;
        }
        if matches!(action, ProfileAction::AddPoint { .. })
            && self
                .profile()
                .is_some_and(|p| p.points.as_slice().len() == MAX_POINTS)
        {
            self.notice = "Maximum 32 points reached.".into();
            return;
        }
        let Ok(token) = self.allocate() else {
            self.notice =
                "Operation tokens exhausted; reopen through a fresh owner session.".into();
            return;
        };
        let operation = ProfileOperation {
            token,
            base_document_revision: revision,
            action,
        };
        self.in_flight = Some((operation.clone(), None));
        match submit(operation) {
            Admission::Accepted => {
                self.notice = "Saving editor operation…".into();
            }
            Admission::Busy => {
                self.in_flight = None;
                self.notice = "Busy; action not accepted. Retry explicitly.".into();
            }
            Admission::Rejected => {
                self.in_flight = None;
                self.notice = "Profile action rejected.".into();
            }
            Admission::Unavailable => {
                self.in_flight = None;
                self.notice = "Application EQ integration unavailable.".into()
            }
        }
    }
    pub fn dialog_name(&mut self, value: &str) {
        self.name_overflow = value.len() > MAX_PROFILE_NAME_BYTES;
        if let Some(Dialog::Edit { name, .. } | Dialog::New { name, .. }) = &mut self.dialog {
            let mut end = value.len().min(MAX_PROFILE_NAME_BYTES + 1);
            while !value.is_char_boundary(end) {
                end -= 1;
            }
            *name = value[..end].into();
        }
    }
    pub fn dialog_copy_current(&mut self, checked: bool) {
        if let Some(Dialog::New { copy_current, .. }) = &mut self.dialog {
            *copy_current = checked;
        }
    }
    /// Explicit Rename/Create/Delete only. Blur never calls this method.
    pub fn accept_dialog(
        &mut self,
        submit: &mut (impl FnMut(ProfileOperation) -> Admission + ?Sized),
    ) {
        if self.pending() || self.uncertain {
            return;
        }
        let Some(dialog) = self.dialog.clone() else {
            return;
        };
        let action = match dialog {
            Dialog::Delete { profile } => ProfileAction::Delete { profile },
            Dialog::Edit { profile, name } => {
                if self.name_overflow {
                    self.notice =
                        "Profile name exceeds 256 UTF-8 bytes; shorten it explicitly.".into();
                    return;
                }
                let Ok(name) = ProfileName::new(&name) else {
                    self.notice = "Profile name must contain 1–64 characters, at most 256 UTF-8 bytes, and no controls.".into();
                    return;
                };
                if self.view.as_ref().is_some_and(|v| {
                    v.saved
                        .profiles
                        .as_slice()
                        .iter()
                        .any(|p| p.name == name && p.id != profile)
                }) {
                    self.notice = "A profile already uses that exact name.".into();
                    return;
                }
                ProfileAction::Rename { profile, name }
            }
            Dialog::New {
                source,
                source_revision,
                name,
                copy_current,
            } => {
                if self.name_overflow {
                    self.notice =
                        "Profile name exceeds 256 UTF-8 bytes; shorten it explicitly.".into();
                    return;
                }
                let Ok(name) = ProfileName::new(&name) else {
                    self.notice = "Profile name must contain 1–64 characters, at most 256 UTF-8 bytes, and no controls.".into();
                    return;
                };
                if self
                    .view()
                    .is_some_and(|v| v.saved.profiles.as_slice().iter().any(|p| p.name == name))
                {
                    self.notice = "A profile already uses that exact name.".into();
                    return;
                }
                if copy_current {
                    if !self.view().is_some_and(|v| {
                        v.saved
                            .profiles
                            .as_slice()
                            .iter()
                            .any(|p| p.id == source && p.revision == source_revision)
                    }) {
                        self.notice =
                            "Source profile changed; cancel and reopen New profile before copying."
                                .into();
                        return;
                    }
                    ProfileAction::Duplicate {
                        profile: source,
                        name,
                    }
                } else {
                    ProfileAction::NewNamed { name }
                }
            }
        };
        self.submit_action(action, submit);
        if self.pending() {
            self.dialog = None;
        }
    }
    pub fn cancel_dialog(&mut self) {
        if !self.pending() && !self.uncertain {
            self.dialog = None;
        }
    }
    pub fn select(&mut self, id: PointId, numeric: bool) {
        if self
            .profile()
            .is_some_and(|p| p.points.as_slice().iter().any(|p| p.id == id))
        {
            if self
                .transaction
                .as_ref()
                .is_some_and(|t| matches!(t.field, Field::Point(point, _) if point != id))
            {
                self.discard_text();
            }
            self.selected = if !numeric && self.selected == Some(id) {
                None
            } else {
                Some(id)
            };
        }
    }
    /// Coincident marker rule: selected hit first, else first committed row.
    pub fn marker_hit(&self, ids: &[PointId]) -> Option<PointId> {
        self.selected.filter(|s| ids.contains(s)).or_else(|| {
            self.rows()
                .iter()
                .find(|p| ids.contains(&p.id))
                .map(|p| p.id)
        })
    }
    pub fn rows(&self) -> Vec<&EqPoint> {
        let mut rows: Vec<_> = self
            .profile()
            .map(|p| p.points.as_slice().iter().collect())
            .unwrap_or_default();
        rows.sort_by(|a, b| a.frequency_hz.get().total_cmp(&b.frequency_hz.get()));
        rows
    }
    /// Publishes owner facts and consumes ONLY a matching operation result.
    /// The caller supplies a cohesive latest snapshot, never a stale ACK payload.
    pub fn publish(
        &mut self,
        mut view: EditorViewModel,
        result: Option<&SaveResult>,
        submit: &mut (impl FnMut(ProfileOperation) -> Admission + ?Sized),
    ) {
        if self
            .view
            .as_ref()
            .is_some_and(|v| view.saved.revision < v.saved.revision)
        {
            return;
        }
        let mut end = view.effective_status.len().min(1024);
        while !view.effective_status.is_char_boundary(end) {
            end -= 1;
        }
        view.effective_status.truncate(end);
        let old_profile = self.profile().map(|p| p.id);
        let mut completed_scalar = None;
        if let (Some((operation, _)), Some(result)) = (&self.in_flight, result)
            && operation.token == result.token
        {
            match result.disposition {
                SaveDisposition::Durable if view.saved.revision >= result.document_revision => {
                    // Only this exact scalar ACK may advance a waiting draft's
                    // base. A newer unrelated snapshot never silently rebases it.
                    if let Some((operation, Some(t))) = &self.in_flight
                        && result.document_revision == view.saved.revision
                        && operation.base_document_revision.get().checked_add(1)
                            == Some(result.document_revision.get())
                        && view.saved.active_profile_id == t.profile
                    {
                        completed_scalar = Some(t.clone());
                    }
                    if let ProfileAction::AddPoint { profile } = operation.action {
                        // The source owner allocates IDs; UI never invents one.
                        self.select_added =
                            self.view.as_ref().map(|v| (profile, v.saved.next_point_id));
                    }
                    self.in_flight = None;
                    self.uncertain = false;
                    self.notice.clear();
                }
                SaveDisposition::Rejected(_) => {
                    let (_, correction) = self.in_flight.take().expect("matching operation");
                    // A newer local edit wins over the older rejected candidate.
                    // Retain its token/base; the older operation cannot own it.
                    if self.transaction.is_none() {
                        self.transaction = correction;
                        if let Ok(token) = self.allocate() {
                            if let Some(t) = &mut self.transaction {
                                t.token = token;
                                t.base_revision = view.saved.revision;
                            }
                        } else {
                            self.transaction = None;
                        }
                    }
                    self.completion_waiting = None;
                    self.uncertain = false;
                    self.navigation = None;
                    self.notice =
                        "Save rejected; durable settings unchanged and correction draft retained."
                            .into();
                }
                SaveDisposition::Uncertain => {
                    self.uncertain = true;
                    self.completion_waiting = None;
                    self.notice =
                        "Save outcome uncertain; awaiting owner readback. No retry admitted.".into()
                }
                _ => (),
            }
        }
        self.view = Some(view);
        let mut resume_completion = None;
        if let Some(saved) = completed_scalar
            && self.scalar(saved.field) == saved.value
            && let Some(t) = self.transaction.as_ref()
            && t.profile == saved.profile
            && t.base_revision == saved.base_revision
        {
            let original = self.scalar(t.field);
            let revision = self.view.as_ref().expect("published view").saved.revision;
            if let (Some(original), Some(t)) = (original, self.transaction.as_mut()) {
                t.original = original;
                t.base_revision = revision;
                if !t.dirty {
                    t.value = Some(original);
                    t.text = present_number(original);
                }
                resume_completion = self.completion_waiting.filter(|token| *token == t.token);
            }
        }
        // No automatic retry after rejection, uncertainty, or a snapshot that
        // cannot prove the exact predecessor. Stale bases still reach the owner.
        if !self.pending() {
            self.completion_waiting = None;
        }
        if old_profile != self.profile().map(|p| p.id) {
            self.selected = None;
            self.transaction = None;
            resume_completion = None;
        }
        if self.selected.is_some_and(|id| {
            !self
                .profile()
                .is_some_and(|p| p.points.as_slice().iter().any(|p| p.id == id))
        }) {
            self.selected = None;
        }
        if let Some((profile, id)) = self.select_added.take()
            && self
                .profile()
                .is_some_and(|p| p.id == profile && p.points.as_slice().iter().any(|p| p.id == id))
        {
            self.selected = Some(id);
        }
        if let Some(token) = resume_completion {
            self.complete(token, submit);
        }
        self.resume_navigation(submit);
    }
    /// Called only by visible projection. Policy text never changes graph/gain
    /// identity or derives admission from saved parameters or an old receipt.
    pub fn effective_status(&self) -> String {
        let Some(v) = &self.view else {
            return "No gain publication; playback is unchanged by this staged editor.".into();
        };
        let Some(d) = v.deferred.filter(|d| {
            d.document == v.saved.revision
                && d.profile == v.saved.active_profile_id
                && v.saved.profiles.as_slice().iter().any(|p| {
                    p.id == d.profile
                        && p.revision == d.profile_revision
                        && p.target_loudness == d.target
                })
        }) else {
            return v.effective_status.clone();
        };
        let matches = |i: IntentStamp| {
            i.document == d.document
                && i.profile == d.profile
                && i.profile_revision == d.profile_revision
                && i.target == d.target
        };
        let cause = match d.reason {
            LiveDeferralReason::ResourceLimit => {
                "this high-load configuration exceeds the qualified live-switch resource bound"
            }
            LiveDeferralReason::Unqualified => {
                "this configuration is not qualified for switching during playback"
            }
        };
        let text = match d.start {
            DeferredStartState::AwaitingNewPlayback => format!(
                "EQ saved. Live update unavailable: {cause}. Use Apply now when available. Play after Stop/end or start a track manually. Pause/Resume, seek and automatic Next retain the admitted settings. Startup qualification is required."
            ),
            DeferredStartState::StartupPending(intent) if matches(intent) => format!(
                "EQ saved. Startup qualification and native acceptance are pending for the new playback start. Live update unavailable: {cause}."
            ),
            DeferredStartState::StartupInterrupted(intent) if matches(intent) =>
                "EQ settings remain saved. Playback stopped before application could be confirmed.".into(),
            DeferredStartState::StartupFailed { intent, reason } if matches(intent) => format!(
                "Saved EQ startup failed: {}. Settings remain saved; last confirmed Applied details remain separate.",
                match reason {
                    DspReason::NumericalAdmissionUnqualified =>
                        "numerical admission is unqualified",
                    DspReason::Busy => "DSP preparation is busy",
                    DspReason::Stale => "startup intent is stale",
                    DspReason::UnsafeCombination => "unsafe EQ combination",
                    DspReason::ResourceLimit => "resource limit",
                    DspReason::HeaderAccountingUnqualified =>
                        "decoder header gain accounting is unqualified",
                    DspReason::CarrierUnqualified => "gain carrier is unqualified",
                    DspReason::PrimingUnqualified => "priming is unqualified",
                    DspReason::OutputRetired => "output was retired",
                    DspReason::NumericalFault => "numerical DSP fault",
                    DspReason::CompilerOwnerStopped => "EQ compiler owner stopped",
                }
            ),
            _ => return v.effective_status.clone(),
        };
        // Typed clauses are fixed-size English copy; retain bounded owner save/
        // error feedback as well, with the policy outcome first in reading order.
        format!("{text}\n{}", v.effective_status)
    }
    pub fn status(&self) -> String {
        let Some(v) = &self.view else {
            return "Editor staged; no saved or applied EQ publication.".into();
        };
        let mut text = format!(
            "Saved: {}",
            self.profile()
                .map(|p| p.name.as_str())
                .unwrap_or("Unavailable")
        );
        if let Some(reply) = &v.dsp
            && let Some(reason) = reply.reason
        {
            text += &format!(" · Processing unavailable: {reason:?}");
        }
        if let Some(applied) = &v.applied {
            let deleted = !v
                .saved
                .profiles
                .as_slice()
                .iter()
                .any(|p| p.id == applied.profile.id);
            text += &format!(
                " · Applied: {}{}",
                applied.profile.name.as_str(),
                if deleted {
                    " (deleted from saved profiles)"
                } else {
                    ""
                }
            );
        } else {
            text += " · No confirmed applied EQ snapshot";
        }
        text
    }
}

fn present_number(value: f64) -> String {
    let text = format!("{value:.2}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" {
        "0".into()
    } else {
        text.into()
    }
}

fn parse_decimal(text: &str) -> Option<f64> {
    // Rust f64 accepts NaN/Inf; the complete decimal grammar explicitly doesn't.
    let bytes = text.as_bytes();
    let mut i = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
    let mut digits = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
        digits += 1;
    }
    if bytes.get(i) == Some(&b'.') {
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
            digits += 1;
        }
    }
    if digits == 0 {
        return None;
    }
    if matches!(bytes.get(i), Some(b'e' | b'E')) {
        i += 1;
        if matches!(bytes.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        let start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if start == i {
            return None;
        }
    }
    if i != bytes.len() {
        return None;
    }
    text.parse::<f64>().ok().filter(|v| v.is_finite())
}

#[cfg(test)]
#[path = "../../dev/tests/eq_editor.rs"]
mod tests;
