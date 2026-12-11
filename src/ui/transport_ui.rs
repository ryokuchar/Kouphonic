//! Separate gain and tracked transport intents with exact acknowledgment fences.
use super::{DisplayState, MainWindow, finish_action_feedback, send};
use kouphonic::application::{
    Application, ApplicationSnapshot, ApplicationState, Command, CommandAdmission, TransportTicket,
};
use slint::{ComponentHandle, SharedString};
use std::{cell::RefCell, rc::Rc, sync::Arc};

/// One gain-only intent; processed preference is distinct from submitted audio.
#[derive(Default)]
pub(super) struct GainIntent {
    pub(super) pending: Option<u64>,
    pub(super) processed: u64,
    pub(super) displayed: f32,
    /// Mute is a UI intent distinct from an editable zero volume level.
    pub(super) muted: bool,
    /// Only the last message written by this gain callback, never owner errors.
    pub(super) feedback: Option<SharedString>,
}
pub(super) fn present_error_snapshot(
    view: &MainWindow,
    snapshot: &ApplicationSnapshot,
    state: &RefCell<DisplayState>,
    gain: &RefCell<GainIntent>,
) {
    super::notification_root::playback_interruption(view, snapshot.playback_interruption);
    let error_changed = match (&state.borrow().last_error, &snapshot.error) {
        (Some(before), Some(after)) => !Arc::ptr_eq(before, after),
        (None, None) => false,
        _ => true,
    };
    if error_changed {
        {
            let mut state = state.borrow_mut();
            state.last_error = snapshot.error.clone();
            state.action_feedback = None;
        }
        // A new owner projection takes the slot, including an identical text.
        gain.borrow_mut().feedback = None;
        super::notification_root::transport(
            view,
            snapshot.database_generation,
            snapshot.error.as_ref(),
        );
    }
}
pub(super) fn finish_gain_feedback(
    view: &MainWindow,
    gain: &RefCell<GainIntent>,
    state: &RefCell<DisplayState>,
    rejection: Option<CommandAdmission>,
) {
    let _ = state;
    gain.borrow_mut().feedback = rejection.map(|error| {
        format!("The volume change was not accepted: {error:?}. Please try again.").into()
    });
    if let Some(message) = gain.borrow().feedback.as_ref() {
        super::notification_root::report(view, super::notifications::Owner::Gain, message);
    } else {
        super::notification_root::resolve_callback(view, super::notifications::Owner::Gain);
    }
}
pub(super) fn present_gain_snapshot(
    view: &MainWindow,
    snapshot: &ApplicationSnapshot,
    intent: &RefCell<GainIntent>,
) {
    let mut intent = intent.borrow_mut();
    if view.get_closing() {
        intent.pending = None;
        intent.feedback = None;
        return;
    }
    if snapshot.gain_processed < intent.processed {
        return;
    }
    if matches!(
        snapshot.state,
        ApplicationState::Closing | ApplicationState::Closed
    ) || (snapshot.state == ApplicationState::Error && snapshot.library_failure.is_none())
    {
        intent.pending = None;
        intent.feedback = None;
        return;
    }
    if snapshot.state != ApplicationState::Ready && snapshot.library_failure.is_none() {
        return;
    }
    intent.processed = snapshot.gain_processed;
    if intent
        .pending
        .is_some_and(|sequence| snapshot.gain_processed < sequence)
    {
        return;
    }
    intent.pending = None;
    intent.displayed = (snapshot.gain * 100.0) as f32;
    let percent = intent.displayed;
    if percent > 0.0 {
        intent.muted = false;
    }
    let muted = intent.muted;
    drop(intent);
    view.set_gain_percent(percent);
    view.set_application_muted(muted);
    if !muted {
        view.set_before_mute(percent);
    }
    view.invoke_hydrate_volume();
}

fn submit_gain_request(
    view: &MainWindow,
    intent: &RefCell<GainIntent>,
    state: &RefCell<DisplayState>,
    admit: &dyn Fn(f64) -> Result<u64, CommandAdmission>,
    percent: f32,
    muted: bool,
) {
    if view.get_closing() || (!view.get_ready() && !view.get_library_failed()) {
        if view.get_closing() {
            intent.borrow_mut().pending = None;
            intent.borrow_mut().feedback = None;
        }
        view.set_gain_percent(intent.borrow().displayed);
        view.invoke_hydrate_volume();
        return;
    }
    match admit(f64::from(percent) / 100.0) {
        Ok(sequence) => {
            {
                let mut intent = intent.borrow_mut();
                intent.pending = Some(sequence);
                intent.displayed = percent;
                intent.muted = muted;
            }
            // Keep the retained level throughout the synchronous projection.
            if muted {
                view.set_application_muted(true);
                view.set_gain_percent(percent);
            } else {
                view.set_gain_percent(percent);
                view.set_application_muted(false);
            }
            if !muted {
                view.set_before_mute(percent);
            }
            finish_gain_feedback(view, intent, state, None);
        }
        Err(error) => {
            // Restore the accepted target and preserve the older pending request.
            view.set_gain_percent(intent.borrow().displayed);
            finish_gain_feedback(view, intent, state, Some(error));
        }
    }
    view.invoke_hydrate_volume();
}
pub(super) fn register_gain_callback(
    view: &MainWindow,
    intent: Rc<RefCell<GainIntent>>,
    state: Rc<RefCell<DisplayState>>,
    admit: impl Fn(f64) -> Result<u64, CommandAdmission> + 'static,
) {
    let admit = Rc::new(admit);
    let mute_intent = intent.clone();
    let mute_state = state.clone();
    let mute_admit = admit.clone();
    let weak = view.as_weak();
    view.on_mute_requested(move |muted| {
        let Some(view) = weak.upgrade() else {
            return;
        };
        let percent = if muted { 0.0 } else { view.get_before_mute() };
        submit_gain_request(
            &view,
            &mute_intent,
            &mute_state,
            &*mute_admit,
            percent,
            muted,
        );
    });
    let weak = view.as_weak();
    view.on_gain(move |value| {
        let Some(view) = weak.upgrade() else {
            return;
        };
        if view.get_application_muted() {
            view.invoke_hydrate_volume();
            return;
        }
        let percent = value.clamp(0.0, 100.0);
        submit_gain_request(&view, &intent, &state, &*admit, percent, false);
    });
}

#[path = "transport_state.rs"]
mod transport_state;
pub(super) use transport_state::{TransportIntent, present_transport_snapshot, project_play_availability};
pub(super) fn register_play_pause_callback(
    view: &MainWindow,
    intent: Rc<RefCell<TransportIntent>>,
    state: Rc<RefCell<DisplayState>>,
    snapshot: impl Fn() -> Option<ApplicationSnapshot> + 'static,
    admit: impl Fn(bool, u64, Option<TransportTicket>) -> Result<TransportTicket, CommandAdmission>
    + 'static,
) {
    let weak = view.as_weak();
    view.on_play_pause(move || {
        let Some(view) = weak.upgrade() else {
            return;
        };
        if view.get_closing() {
            return;
        }
        let pending = intent.borrow().pending;
        let stop = pending.map_or_else(
            || view.get_transport_stoppable(),
            |(_, stoppable)| stoppable,
        );
        let expected_epoch = if stop || pending.is_some() {
            0
        } else {
            let Some(snapshot) = snapshot() else {
                return;
            };
            snapshot.transport_epoch
        };
        match admit(stop, expected_epoch, pending.map(|(ticket, _)| ticket)) {
            Ok(ticket) => {
                intent.borrow_mut().pending = Some((ticket, !stop));
                view.set_transport_stoppable(!stop);
                finish_action_feedback(&view, &state, None);
            }
            Err(error) => finish_action_feedback(&view, &state, Some(error)),
        }
    });
}

pub(super) fn register_transport_callbacks(
    view: &MainWindow,
    app: &Rc<Application>,
    state: &Rc<RefCell<DisplayState>>,
) -> Rc<RefCell<TransportIntent>> {
    let intent = Rc::new(RefCell::new(TransportIntent::default()));
    macro_rules! action {
        ($callback:ident, $command:expr) => {{
            let app = app.clone();
            let state = state.clone();
            let weak = view.as_weak();
            view.$callback(move || {
                if let Some(view) = weak.upgrade() {
                    send(&app, &view, &state, $command);
                }
            });
        }};
    }
    action!(on_play, Command::Play);
    {
        let source = app.clone();
        let admission = app.clone();
        register_play_pause_callback(
            view,
            intent.clone(),
            state.clone(),
            move || source.snapshot(),
            move |stop, epoch, predecessor| admission.try_play_pause(stop, epoch, predecessor),
        );
    }
    action!(on_pause, Command::Pause);
    action!(on_previous, Command::Previous);
    action!(on_next, Command::Next);
    action!(on_cancel_import, Command::CancelImport);
    intent
}
