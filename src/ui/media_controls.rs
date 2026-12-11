//! SMTC requests reenter the same transport callbacks as the dock and tray.
use super::{
    MainWindow,
    transport_ui::{TransportIntent, present_transport_snapshot, project_play_availability},
};
use kouphonic::{
    application::{ApplicationSnapshot, CommandAdmission, MediaCommand, TransportTicket},
    media_controls::{Button, Controls, Cover, CoverKey, NowPlaying, REQUEST_CAPACITY, State},
    playback::device::DeviceState,
};
use slint::ComponentHandle;
use std::cell::RefCell;
use windows::Media::MediaPlaybackStatus;

pub(super) fn dispatch(
    view: &MainWindow,
    button: Button,
    intent: &RefCell<TransportIntent>,
    admit: impl FnOnce(MediaCommand) -> Result<TransportTicket, CommandAdmission>,
) -> Result<bool, CommandAdmission> {
    if view.get_closing() {
        return Ok(false);
    }
    let stoppable = intent
        .borrow()
        .pending
        .map_or(view.get_transport_stoppable(), |(_, value)| value);
    let request = match button {
        // Use explicit commands, never a toggle's old predecessor after a skip.
        Button::Play if !stoppable && view.get_can_play() && !view.get_transport_blocked() => {
            Some((MediaCommand::Play, true))
        }
        Button::Pause if stoppable => Some((MediaCommand::Pause, false)),
        Button::Previous if view.get_can_play() => Some((MediaCommand::Previous, stoppable)),
        Button::Next if view.get_can_play() => Some((MediaCommand::Next, stoppable)),
        _ => None,
    };
    if let Some((command, stoppable)) = request {
        let ticket = admit(command)?;
        intent.borrow_mut().pending = Some((ticket, stoppable));
        view.set_transport_stoppable(stoppable);
        return Ok(true);
    }
    Ok(false)
}

/// Reconcile owner state before looking at an explicit command. An older
/// snapshot still cannot replace a newer locally admitted desired state.
pub(super) fn reconcile(
    view: &MainWindow,
    snapshot: &ApplicationSnapshot,
    intent: &RefCell<TransportIntent>,
    pending_row: bool,
) {
    present_transport_snapshot(view, snapshot, intent);
    view.set_transport_blocked(
        snapshot.sources.removing
            || snapshot.playback.as_ref().is_some_and(|p| {
                matches!(
                    p.state,
                    DeviceState::StoppingIO | DeviceState::Closing | DeviceState::Closed
                )
            }),
    );
    project_play_availability(view, snapshot, pending_row);
}

fn publish_session<T>(
    session: &mut Option<T>,
    publish: impl FnOnce(&mut T) -> windows_core::Result<()>,
    close: impl FnOnce(&mut T) -> Result<(), String>,
) -> Result<(), String> {
    let Some(owner) = session.as_mut() else {
        return Ok(());
    };
    if let Err(error) = publish(owner) {
        let mut owner = session.take().expect("the failing session is retained");
        let cleanup = close(&mut owner);
        return Err(match cleanup {
            Ok(()) => format!("Windows media controls stopped updating: {error}"),
            Err(cleanup) => format!(
                "Windows media controls stopped updating: {error}. Cleanup also failed: {cleanup}"
            ),
        });
    }
    Ok(())
}

fn status(state: Option<DeviceState>, has_track: bool) -> MediaPlaybackStatus {
    match state {
        Some(DeviceState::Playing | DeviceState::Draining) => MediaPlaybackStatus::Playing,
        Some(DeviceState::Opening | DeviceState::StoppingIO) => MediaPlaybackStatus::Changing,
        Some(DeviceState::Paused | DeviceState::DeviceLost) if has_track => {
            MediaPlaybackStatus::Paused
        }
        _ => MediaPlaybackStatus::Stopped,
    }
}

/// Serialize target changes, while Pause can interrupt the original owner.
/// At most 32 deferred requests plus the native callback FIFO's 32 are retained.
#[derive(Default)]
pub(super) struct RequestProgress {
    awaiting: Option<TransportTicket>,
    deferred: [Option<Button>; REQUEST_CAPACITY],
    deferred_len: usize,
}
impl RequestProgress {
    fn pop(&mut self) -> Option<Button> {
        if self.deferred_len == 0 {
            return None;
        }
        let head = self.deferred[0].take();
        self.deferred.copy_within(1..self.deferred_len, 0);
        self.deferred_len -= 1;
        self.deferred[self.deferred_len] = None;
        head
    }
    fn supersede_queued_play(&mut self) {
        let mut retained = 0;
        for index in 0..self.deferred_len {
            if matches!(self.deferred[index], Some(Button::Previous | Button::Next)) {
                self.deferred[retained] = self.deferred[index];
                retained += 1;
            }
        }
        self.deferred[retained..].fill(None);
        self.deferred_len = retained;
    }
    pub(super) fn service(
        &mut self,
        view: &MainWindow,
        snapshot: &ApplicationSnapshot,
        intent: &RefCell<TransportIntent>,
        pending_row: bool,
        mut next: impl FnMut() -> Option<Button>,
        mut admit: impl FnMut(MediaCommand) -> Result<TransportTicket, CommandAdmission>,
        mut feedback: impl FnMut(Option<CommandAdmission>),
    ) {
        reconcile(view, snapshot, intent, pending_row);
        if view.get_closing() {
            return;
        }
        // One rendered batch must retain definite nonadmission even if a
        // later request (notably priority Pause) succeeds before rendering.
        let mut rejected = false;
        let mut report = |outcome: Option<CommandAdmission>| match outcome {
            Some(error) => {
                rejected = true;
                feedback(Some(error));
            }
            None if !rejected => feedback(None),
            None => (),
        };
        // Read fresh native input before the wait fence. A held driver/setup
        // call cannot prevent a later Pause from reaching real admission.
        if self.awaiting.is_some() {
            let mut paused = false;
            for _ in 0..REQUEST_CAPACITY {
                let Some(button) = next() else { break };
                if button == Button::Pause {
                    match dispatch(view, button, intent, &mut admit) {
                        Ok(true) => {
                            self.supersede_queued_play();
                            self.awaiting = intent.borrow().pending.map(|(ticket, _)| ticket);
                            paused = true;
                            report(None);
                        }
                        Err(error) => report(Some(error)),
                        Ok(false) => self.supersede_queued_play(),
                    }
                } else if self.deferred_len < REQUEST_CAPACITY {
                    self.deferred[self.deferred_len] = Some(button);
                    self.deferred_len += 1;
                } else {
                    // Retain older requests and report definite nonadmission.
                    // Keep draining the finite native batch to discover Pause.
                    report(Some(CommandAdmission::Full));
                }
            }
            if paused {
                return;
            }
        }
        if let Some(ticket) = self.awaiting {
            if !snapshot.transport_settled(ticket)
                || snapshot.queues.busy
                || snapshot.playback.as_ref().is_some_and(|p| {
                    matches!(
                        p.state,
                        DeviceState::Opening
                            | DeviceState::StoppingIO
                            | DeviceState::Closing
                            | DeviceState::Closed
                    )
                })
            {
                return;
            }
            self.awaiting = None;
        }
        for _ in 0..REQUEST_CAPACITY {
            let Some(button) = self.pop().or_else(&mut next) else {
                break;
            };
            match dispatch(view, button, intent, &mut admit) {
                Ok(true) => {
                    self.awaiting = intent.borrow().pending.map(|(ticket, _)| ticket);
                    report(None);
                    break;
                }
                Err(error) => report(Some(error)),
                Ok(false) => (),
            }
        }
    }
    #[cfg(test)]
    pub(super) fn idle(&self) -> bool {
        self.awaiting.is_none() && self.deferred_len == 0
    }
}

#[derive(Default)]
pub(super) struct Binding {
    attempted: bool,
    controls: Option<Controls>,
    progress: RequestProgress,
}
impl Binding {
    pub(super) fn active(&self) -> bool {
        self.controls.is_some()
    }

    pub(super) fn publish_media(
        &mut self,
        snapshot: &ApplicationSnapshot,
        key: Option<CoverKey>,
        cover: Option<Cover>,
    ) -> Result<(), String> {
        if let Some(controls) = &mut self.controls {
            let media = snapshot.playing.map(|track| NowPlaying {
                track,
                title: snapshot.playing_title.clone(),
                artist: snapshot.playing_artist.clone(),
                cover: key,
            });
            controls
                .publish_media(media, cover)
                .map_err(|error| format!("Windows media information could not update: {error}"))?;
        }
        Ok(())
    }

    pub(super) fn close(&mut self) -> Result<(), String> {
        self.attempted = true;
        if let Some(mut controls) = self.controls.take() {
            controls
                .close()
                .map_err(|error| format!("Windows media controls could not close: {error}"))?;
        }
        Ok(())
    }
    pub(super) fn poll(
        &mut self,
        view: &MainWindow,
        snapshot: &ApplicationSnapshot,
        intent: &RefCell<TransportIntent>,
        pending_row: bool,
        admit: impl FnMut(MediaCommand) -> Result<TransportTicket, CommandAdmission>,
        feedback: impl FnMut(Option<CommandAdmission>),
    ) -> Result<(), String> {
        if view.get_closing() {
            // No retry can recreate a session during original-owner shutdown.
            return self.close();
        }
        reconcile(view, snapshot, intent, pending_row);
        if !self.attempted {
            match Controls::attach(view.window()) {
                Ok(Some(controls)) => {
                    self.controls = Some(controls);
                    self.attempted = true;
                }
                Ok(None) => return Ok(()),
                Err(error) => {
                    self.attempted = true;
                    return Err(format!("Windows media controls are unavailable: {error}"));
                }
            }
        }
        let Some(controls) = self.controls.as_mut() else {
            return Ok(());
        };
        self.progress.service(
            view,
            snapshot,
            intent,
            pending_row,
            || controls.take_request(),
            admit,
            feedback,
        );
        let overflow = controls.take_overflow();
        let state = State {
            play: view.get_can_play() && !view.get_transport_blocked(),
            pause: view.get_transport_stoppable(),
            navigate: view.get_can_play(),
            status: status(
                snapshot.playback.as_ref().map(|p| p.state),
                snapshot.playing.is_some(),
            ),
        };
        publish_session(
            &mut self.controls,
            |controls| controls.publish(state),
            Controls::close,
        )?;
        if overflow {
            return Err("Too many Windows media commands arrived at once. Some commands were not accepted; please try again.".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_publication_explicitly_closes_and_retains_both_errors() {
        struct Session {
            closed: bool,
        }
        let mut session = Some(Session { closed: false });
        let error = publish_session(
            &mut session,
            |_| {
                Err(windows_core::Error::new(
                    windows_core::HRESULT(0x80004005u32 as i32),
                    "publish witness",
                ))
            },
            |session| {
                assert!(!session.closed);
                session.closed = true;
                Err("disable witness; remove-handler witness".into())
            },
        )
        .unwrap_err();
        assert!(session.is_none());
        assert!(error.contains("publish witness"), "{error}");
        assert!(error.contains("disable witness"), "{error}");
        assert!(error.contains("remove-handler witness"), "{error}");
    }
    #[test]
    fn system_status_follows_owner_state_without_resuming_device_loss() {
        for state in [DeviceState::Playing, DeviceState::Draining] {
            assert_eq!(status(Some(state), true), MediaPlaybackStatus::Playing);
        }
        for state in [DeviceState::Opening, DeviceState::StoppingIO] {
            assert_eq!(status(Some(state), true), MediaPlaybackStatus::Changing);
        }
        for state in [DeviceState::Paused, DeviceState::DeviceLost] {
            assert_eq!(status(Some(state), true), MediaPlaybackStatus::Paused);
        }
        for state in [
            DeviceState::Stopped,
            DeviceState::Ended,
            DeviceState::Error,
            DeviceState::Closing,
            DeviceState::Closed,
        ] {
            assert_eq!(status(Some(state), true), MediaPlaybackStatus::Stopped);
        }
        assert_eq!(status(None, false), MediaPlaybackStatus::Stopped);
        assert_eq!(
            status(Some(DeviceState::Paused), false),
            MediaPlaybackStatus::Stopped
        );
    }
}
