//! Callback-owned feedback never replaces or acknowledges an owner error.
use super::{DisplayState, MainWindow};
use kouphonic::application::{Application, Command, CommandAdmission};
use slint::SharedString;
use std::{cell::RefCell, path::PathBuf};

pub(super) fn finish_picker_result(
    view: &MainWindow,
    state: &RefCell<DisplayState>,
    result: Result<Option<PathBuf>, String>,
    admit: impl FnOnce(PathBuf) -> Result<(), CommandAdmission>,
) {
    match result {
        Ok(Some(path)) => {
            if present_action_admission(view, state, admit(path)) {
                view.set_import_label(
                    "Import request accepted. Waiting for the library worker…".into(),
                );
            }
        }
        Ok(None) => (),
        Err(error) => finish_action_feedback_text(view, state, || {
            Some(format!("The music picker could not open: {error}").into())
        }),
    }
}
pub(super) fn finish_action_feedback(
    view: &MainWindow,
    state: &RefCell<DisplayState>,
    rejection: Option<CommandAdmission>,
) {
    finish_action_feedback_text(view, state, || {
        rejection.map(|error| {
            format!("The action was not accepted: {error:?}. Please try again.").into()
        })
    });
}
pub(super) fn finish_action_feedback_text(
    view: &MainWindow,
    state: &RefCell<DisplayState>,
    feedback: impl FnOnce() -> Option<SharedString>,
) {
    let feedback = feedback();
    state.borrow_mut().action_feedback = feedback.clone();
    if let Some(message) = feedback {
        super::notification_root::report(view, super::notifications::Owner::Feedback, message);
    } else {
        super::notification_root::resolve_callback(view, super::notifications::Owner::Feedback);
    }
}

#[cfg(test)]
pub(super) struct FeedbackProjection {
    pub(super) message: Option<SharedString>,
    pub(super) owned: Option<SharedString>,
}

/// Pure ownership decision shared by action and gain callbacks. An unchanged
/// dismissed owner error still has priority; equal text is not a new owner ACK.
#[cfg(test)]
pub(super) fn callback_feedback(
    visible: SharedString,
    previous: Option<SharedString>,
    owner_error: bool,
    feedback: impl FnOnce() -> Option<SharedString>,
) -> FeedbackProjection {
    let mut projection = FeedbackProjection {
        message: None,
        owned: None,
    };
    if owner_error {
        return projection;
    }
    let owned = previous.is_some_and(|text| text == visible);
    match feedback() {
        None if owned => projection.message = Some("".into()),
        Some(text) if visible.is_empty() || owned => {
            projection.message = Some(text.clone());
            projection.owned = Some(text);
        }
        _ => (),
    }
    projection
}
pub(super) fn present_action_admission(
    view: &MainWindow,
    state: &RefCell<DisplayState>,
    result: Result<(), CommandAdmission>,
) -> bool {
    finish_action_feedback(view, state, result.err());
    result.is_ok()
}
pub(super) fn send(
    app: &Application,
    view: &MainWindow,
    state: &RefCell<DisplayState>,
    command: Command,
) -> bool {
    present_action_admission(view, state, app.try_command(command))
}
