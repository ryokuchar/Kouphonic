//! Real production dispatcher/projection and Application admission; no audio.
use super::*;
use kouphonic::{
    application::{
        ApplicationSnapshot, ApplicationState, CommandAdmission, MediaCommand, TransportTicket,
    },
    media_controls::Button,
};
use slint::ComponentHandle;
use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};
slint::slint! { export component MainWindow inherits Window {
 in property <bool> closing; in property <bool> can-play;
 in property <bool> transport-blocked; in-out property <bool> transport-stoppable;
}}
#[allow(dead_code)]
#[path = "../../src/ui/media_controls.rs"]
mod media_ui;
#[allow(dead_code)]
#[path = "../../src/platform/media_controls.rs"]
mod native_controls;
#[allow(dead_code)]
#[path = "../../src/ui/transport_state.rs"]
mod transport_ui;
fn run(test: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(4 * 1024 * 1024)
        .spawn(move || {
            use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
            struct Software;
            impl slint::platform::Platform for Software {
                fn create_window_adapter(
                    &self,
                ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError>
                {
                    Ok(MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer))
                }
            }
            slint::platform::set_platform(Box::new(Software)).unwrap();
            test();
        })
        .unwrap()
        .join()
        .unwrap();
}
struct Admission {
    harness: RefCell<Option<Harness>>,
    intent: RefCell<transport_ui::TransportIntent>,
    events: RefCell<Vec<MediaCommand>>,
}
impl Admission {
    fn new() -> Self {
        Self {
            harness: RefCell::new(Some(Harness::new())),
            intent: RefCell::default(),
            events: RefCell::default(),
        }
    }
    fn admit(&self, command: MediaCommand) -> Result<TransportTicket, CommandAdmission> {
        let began = Instant::now();
        loop {
            let result = self
                .harness
                .borrow()
                .as_ref()
                .unwrap()
                .app
                .try_media_command(command);
            if result == Err(CommandAdmission::Busy) && began.elapsed() < Duration::from_secs(2) {
                std::thread::yield_now();
                continue;
            }
            if result.is_ok() {
                self.events.borrow_mut().push(command);
            }
            return result;
        }
    }
    fn dispatch(&self, view: &MainWindow, button: Button) {
        media_ui::dispatch(view, button, &self.intent, |c| self.admit(c)).unwrap();
    }
}
impl Drop for Admission {
    fn drop(&mut self) {
        self.harness.get_mut().take().unwrap().close();
    }
}
#[test]
fn explicit_play_pause_are_idempotent_before_owner_ack() {
    run(|| {
        let view = MainWindow::new().unwrap();
        view.set_can_play(true);
        let a = Admission::new();
        for b in [
            Button::Play,
            Button::Play,
            Button::Pause,
            Button::Pause,
            Button::Play,
            Button::Previous,
            Button::Next,
        ] {
            a.dispatch(&view, b);
        }
        assert_eq!(
            *a.events.borrow(),
            [
                MediaCommand::Play,
                MediaCommand::Pause,
                MediaCommand::Play,
                MediaCommand::Previous,
                MediaCommand::Next
            ]
        );
        assert!(view.get_transport_stoppable());
    });
}
#[test]
fn mixed_navigation_batches_use_real_admission_without_stale_predecessors() {
    run(|| {
        for (initial, buttons, expected, final_playing) in [
            (
                true,
                [Button::Pause, Button::Next, Button::Play],
                [MediaCommand::Pause, MediaCommand::Next, MediaCommand::Play],
                true,
            ),
            (
                false,
                [Button::Play, Button::Next, Button::Pause],
                [MediaCommand::Play, MediaCommand::Next, MediaCommand::Pause],
                false,
            ),
        ] {
            let view = MainWindow::new().unwrap();
            view.set_can_play(true);
            view.set_transport_stoppable(initial);
            let a = Admission::new();
            for b in buttons {
                a.dispatch(&view, b);
            }
            assert_eq!(*a.events.borrow(), expected);
            assert_eq!(view.get_transport_stoppable(), final_playing);
            media_ui::reconcile(&view, &ApplicationSnapshot::default(), &a.intent, false);
            assert_eq!(view.get_transport_stoppable(), final_playing);
        }
    });
}
#[test]
fn fresh_projection_replaces_stale_stoppable_availability_and_blocked_values() {
    run(|| {
        let view = MainWindow::new().unwrap();
        let a = Admission::new();
        view.set_transport_stoppable(true);
        view.set_can_play(false);
        view.set_transport_blocked(true);
        let mut s = ApplicationSnapshot {
            state: ApplicationState::Ready,
            selected: Some(kouphonic::query::TrackId::new(1).unwrap()),
            ..Default::default()
        };
        media_ui::reconcile(&view, &s, &a.intent, false);
        assert!(!view.get_transport_stoppable());
        assert!(view.get_can_play());
        assert!(!view.get_transport_blocked());
        a.dispatch(&view, Button::Play);
        assert_eq!(*a.events.borrow(), [MediaCommand::Play]);
        s.transport_processed = u64::MAX;
        s.transport_stoppable = true;
        view.set_transport_stoppable(false);
        media_ui::reconcile(&view, &s, &a.intent, false);
        a.dispatch(&view, Button::Pause);
        assert_eq!(
            *a.events.borrow(),
            [MediaCommand::Play, MediaCommand::Pause]
        );
        s.state = ApplicationState::Starting;
        s.selected = None;
        media_ui::reconcile(&view, &s, &a.intent, false);
        assert!(!view.get_can_play());
        a.dispatch(&view, Button::Play);
        assert_eq!(a.events.borrow().len(), 2);
    });
}
#[test]
fn guards_and_close_reject_unavailable_requests() {
    run(|| {
        let view = MainWindow::new().unwrap();
        let a = Admission::new();
        for b in [Button::Play, Button::Pause, Button::Previous, Button::Next] {
            a.dispatch(&view, b);
        }
        assert!(a.events.borrow().is_empty());
        view.set_can_play(true);
        view.set_transport_blocked(true);
        a.dispatch(&view, Button::Play);
        assert!(a.events.borrow().is_empty());
        view.set_transport_stoppable(true);
        a.dispatch(&view, Button::Pause);
        assert_eq!(*a.events.borrow(), [MediaCommand::Pause]);
        view.set_closing(true);
        view.set_transport_stoppable(true);
        for b in [Button::Play, Button::Pause, Button::Previous, Button::Next] {
            a.dispatch(&view, b);
        }
        assert_eq!(a.events.borrow().len(), 1);
    });
}
#[test]
fn hidden_player_keeps_media_commands() {
    run(|| {
        let view = MainWindow::new().unwrap();
        view.set_can_play(true);
        let a = Admission::new();
        view.show().unwrap();
        view.hide().unwrap();
        for b in [Button::Play, Button::Next, Button::Previous, Button::Pause] {
            a.dispatch(&view, b);
        }
        assert!(!view.window().is_visible());
        assert_eq!(
            *a.events.borrow(),
            [
                MediaCommand::Play,
                MediaCommand::Next,
                MediaCommand::Previous,
                MediaCommand::Pause
            ]
        );
    });
}
#[test]
fn missing_native_window_defers_registration_and_close_is_final() {
    run(|| {
        let view = MainWindow::new().unwrap();
        let s = ApplicationSnapshot::default();
        let mut b = media_ui::Binding::default();
        let i = RefCell::default();
        b.poll(
            &view,
            &s,
            &i,
            false,
            |_| panic!("no native command"),
            |_| {},
        )
        .unwrap();
        view.set_closing(true);
        b.close().unwrap();
        view.set_closing(false);
        b.poll(
            &view,
            &s,
            &i,
            false,
            |_| panic!("no native command"),
            |_| {},
        )
        .unwrap();
    });
}

// Real mailbox/owner/queue control with generated WAV and deterministic output.

fn batch(commands: &[MediaCommand], initially_playing: bool, finally_playing: bool) {
    let mut h = Harness::new();
    let queue = h.create("Media sequence", Some(1));
    h.queue(QueueCommand::Append {
        stamp: h.stamp(queue),
        track: TrackId::new(2).unwrap(),
    });
    h.queue(QueueCommand::Select(queue));
    h.send(Command::Play);
    h.settle();
    if !initially_playing {
        h.send(Command::Pause);
        h.settle();
    }
    // Queue-idle alone is not the render owner's Pause/Resume completion.
    // Establish the case's actual starting state before sending native input.
    until(|| {
        h.tick();
        (h.state().state
            == if initially_playing {
                DeviceState::Playing
            } else {
                DeviceState::Paused
            })
        .then_some(())
    });
    // All native requests arrive together. The production service preserves
    // FIFO through actual mailbox processing and asynchronous queue retirement.
    let view = MainWindow::new().unwrap();
    let intent = RefCell::default();
    let mut progress = media_ui::RequestProgress::default();
    let mut requests: std::collections::VecDeque<_> = commands
        .iter()
        .map(|command| match command {
            MediaCommand::Play => Button::Play,
            MediaCommand::Pause => Button::Pause,
            MediaCommand::Previous => Button::Previous,
            MediaCommand::Next => Button::Next,
        })
        .collect();
    let began = Instant::now();
    let mut admitted = Vec::new();
    loop {
        h.tick();
        // run() refreshes this revision before publishing. The older queue-only
        // fixture normally bypasses UI availability, so supply that real revision
        // here rather than accepting its unrelated default-zero view cache.
        h.owner.view.database_generation = h.owner.library.database_generation();
        h.owner.publish();
        let snapshot = h.app.snapshot().unwrap();
        progress.service(
            &view,
            &snapshot,
            &intent,
            false,
            || requests.pop_front(),
            |command| {
                let ticket = h.app.try_media_command(command)?;
                admitted.push(command);
                Ok(ticket)
            },
            |error| assert!(error.is_none(), "{error:?}"),
        );
        h.drain_commands();
        if requests.is_empty() && progress.idle() {
            break;
        }
        assert!(
            began.elapsed() < Duration::from_secs(15),
            "media service did not settle: {:?}",
            h.owner.view
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    let expected = if commands == [MediaCommand::Play, MediaCommand::Next, MediaCommand::Pause] {
        vec![MediaCommand::Play, MediaCommand::Pause, MediaCommand::Next]
    } else {
        commands.to_vec()
    };
    assert_eq!(
        admitted, expected,
        "every explicit request must reach real admission"
    );
    assert_eq!(
        h.owner.view.transport_ack.unwrap().outcome,
        if admitted.last() == Some(&MediaCommand::Next) {
            TransportOutcome::Superseded
        } else {
            TransportOutcome::Accepted
        }
    );
    let started = Instant::now();
    let expected_state = if finally_playing { DeviceState::Playing } else { DeviceState::Paused };
    let adjacent = Some(TrackId::new(2).unwrap());
    loop {
        h.tick();
        let snapshot = h.state();
        if snapshot.state == expected_state && h.owner.view.queues.target == adjacent {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(15),
            "Media sequence {commands:?}: wanted {expected_state:?} for {adjacent:?}; state={:?}, effective={:?}, queues={:?}, error={:?}",
            snapshot.state, h.owner.queues.effective, h.owner.view.queues, h.owner.view.error,
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(
        h.owner.playback_intent,
        if finally_playing {
            PlaybackIntent::Playing
        } else {
            PlaybackIntent::Paused
        }
    );
    h.close();
}

#[test]
fn pause_and_stop_at_an_idle_queue_preserve_intent_before_output_ack() {
    for (command, expected) in [
        (Command::Pause, DesiredState::Paused),
        (Command::Stop, DesiredState::Stopped),
    ] {
        let mut h = Harness::new();
        h.row(1);
        h.settle();
        assert_eq!(h.state().state, DeviceState::Playing);
        assert!(h.owner.queues.job.is_none());
        h.send(command);
        assert_eq!(h.owner.queues.effective, expected);
        h.close();
    }
}
#[test]
fn media_pause_next_play_batch_keeps_final_play_and_adjacent_target() {
    run(|| {
        batch(
            &[MediaCommand::Pause, MediaCommand::Next, MediaCommand::Play],
            true,
            true,
        )
    });
}
#[test]
fn media_play_next_pause_batch_keeps_final_pause_and_adjacent_target() {
    run(|| {
        batch(
            &[MediaCommand::Play, MediaCommand::Next, MediaCommand::Pause],
            false,
            false,
        )
    });
}

fn publish_media(h: &mut Harness) -> ApplicationSnapshot {
    h.owner.view.database_generation = h.owner.library.database_generation();
    h.owner.publish();
    h.app.snapshot().unwrap()
}
fn media_turn(
    h: &mut Harness,
    view: &MainWindow,
    intent: &RefCell<transport_ui::TransportIntent>,
    progress: &mut media_ui::RequestProgress,
    requests: &mut std::collections::VecDeque<Button>,
    admitted: &mut Vec<MediaCommand>,
) {
    h.tick();
    let snapshot = publish_media(h);
    progress.service(
        view,
        &snapshot,
        intent,
        false,
        || requests.pop_front(),
        |command| {
            let ticket = h.app.try_media_command(command)?;
            admitted.push(command);
            Ok(ticket)
        },
        |error| assert!(error.is_none(), "{error:?}"),
    );
    h.drain_commands();
}
fn held_pause(navigation: bool) {
    let mut h = Harness::new();
    h.owner.enable_queue_boundary_runtime();
    let queue = h.create("Held media cancellation", Some(1));
    for track in [2, 3] {
        h.queue(QueueCommand::Append {
            stamp: h.stamp(queue),
            track: TrackId::new(track).unwrap(),
        });
    }
    h.queue(QueueCommand::Select(queue));
    if navigation {
        h.send(Command::Play);
        h.settle();
        until(|| {
            h.tick();
            (h.state().state == DeviceState::Playing).then_some(())
        });
    }
    let before = h.simulation.output_audit();
    let gate = h.simulation.setup_gate.clone();
    let hold = gate.arm();
    let view = MainWindow::new().unwrap();
    let intent = RefCell::default();
    let mut progress = media_ui::RequestProgress::default();
    let mut requests = std::collections::VecDeque::from([if navigation {
        Button::Next
    } else {
        Button::Play
    }]);
    let mut admitted = Vec::new();
    media_turn(
        &mut h,
        &view,
        &intent,
        &mut progress,
        &mut requests,
        &mut admitted,
    );
    until(|| {
        h.tick();
        gate.reached.load(Ordering::Acquire).then_some(())
    });
    assert_eq!(h.owner.queues.phase, Phase::Target);
    let held_target = h.owner.queues.target.unwrap();
    let held_snapshot = h.state();
    assert_eq!(held_target.source_session, held_snapshot.source_session);
    assert_eq!(
        h.owner.view.queues.target,
        Some(TrackId::new(if navigation { 2 } else { 1 }).unwrap())
    );
    let old_retirement = h.owner.view.queues.last_retirement;
    // A deferred navigation must retain its place, while a duplicate Play
    // before Pause must never resume after cancellation of this held owner.
    requests.push_back(if navigation {
        Button::Next
    } else {
        Button::Play
    });
    requests.push_back(Button::Pause);
    media_turn(
        &mut h,
        &view,
        &intent,
        &mut progress,
        &mut requests,
        &mut admitted,
    );
    assert_eq!(admitted.last(), Some(&MediaCommand::Pause));
    assert_eq!(
        h.owner.view.transport_ack.unwrap().outcome,
        TransportOutcome::Accepted
    );
    assert_eq!(
        h.owner.playback_intent,
        PlaybackIntent::Paused,
        "Pause must cancel before releasing setup"
    );
    assert!(
        !h.state().worker_completed,
        "the held original owner has not joined"
    );
    assert_ne!(
        h.state().state,
        DeviceState::Opening,
        "Pause must interrupt Opening before release"
    );
    assert_eq!(
        h.owner.view.queues.last_retirement, old_retirement,
        "do not fabricate retirement while held"
    );
    assert_eq!(
        h.simulation.output_audit().2,
        before.2,
        "held setup must not Start"
    );
    assert_eq!(
        h.owner.view.queues.target,
        Some(TrackId::new(if navigation { 2 } else { 1 }).unwrap())
    );
    drop(hold);
    let began = Instant::now();
    loop {
        media_turn(
            &mut h,
            &view,
            &intent,
            &mut progress,
            &mut requests,
            &mut admitted,
        );
        if requests.is_empty() && progress.idle() {
            break;
        }
        assert!(
            began.elapsed() < Duration::from_secs(15),
            "held media cleanup: {:?}",
            h.owner.view
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    h.settle();
    until(|| {
        h.tick();
        (h.state().state == DeviceState::Paused).then_some(())
    });
    assert_eq!(
        h.owner.view.queues.target,
        Some(TrackId::new(if navigation { 3 } else { 1 }).unwrap())
    );
    assert_eq!(
        h.simulation.output_audit().2,
        before.2,
        "canceled setup/deferred paused navigation must never Start"
    );
    if navigation {
        // This receipt belongs to the canceled held source, not the new paused
        // destination's worker flags. Do not infer joins from that new facade.
        let retirement = h.owner.view.queues.last_retirement.unwrap();
        assert_eq!(retirement.retired_generation, held_snapshot.generation);
        assert_eq!(retirement.source_session, held_snapshot.source_session);
        assert!(retirement.io_completed && retirement.output_owner_joined && retirement.reusable);
        assert!(retirement.notification_error.is_none());
    } else {
        // Same-source Pause owns this task's completion; an older queue
        // transition receipt is not evidence for this held Resume epoch.
        let paused = h.state();
        assert_eq!(paused.source_session, held_snapshot.source_session);
        assert!(paused.generation >= held_snapshot.generation);
        assert!(paused.worker_completed);
    }
    assert_eq!(
        admitted,
        if navigation {
            vec![MediaCommand::Next, MediaCommand::Pause, MediaCommand::Next]
        } else {
            vec![MediaCommand::Play, MediaCommand::Pause]
        }
    );
    assert!(h.owner.view.error.is_none(), "{:?}", h.owner.view.error);
    h.close();
}
#[test]
fn media_pause_cancels_held_play_before_setup_release_without_replaying_queued_play() {
    run(|| held_pause(false));
}
#[test]
fn media_pause_cancels_held_navigation_before_release_and_preserves_deferred_next_order() {
    run(|| held_pause(true));
}

#[test]
fn media_saturation_rejection_survives_later_pause_success_in_same_batch() {
    run(|| {
        let view = MainWindow::new().unwrap();
        let admission = Admission::new();
        let mut snapshot = ApplicationSnapshot {
            state: ApplicationState::Ready,
            selected: Some(TrackId::new(1).unwrap()),
            ..Default::default()
        };
        let mut progress = media_ui::RequestProgress::default();
        let mut requests = std::collections::VecDeque::from([Button::Play]);
        progress.service(
            &view,
            &snapshot,
            &admission.intent,
            false,
            || requests.pop_front(),
            |command| admission.admit(command),
            |error| assert!(error.is_none()),
        );
        // The original real admitted ticket is deliberately unprocessed.
        // Fill the fixed deferred lane without admitting/replaying navigation.
        requests.extend(std::iter::repeat_n(Button::Next, 32));
        progress.service(
            &view,
            &snapshot,
            &admission.intent,
            false,
            || requests.pop_front(),
            |command| admission.admit(command),
            |error| assert!(error.is_none()),
        );
        assert_eq!(*admission.events.borrow(), [MediaCommand::Play]);
        requests.extend([Button::Next, Button::Pause]);
        let mut visible = None;
        let mut feedback = Vec::new();
        progress.service(
            &view,
            &snapshot,
            &admission.intent,
            false,
            || requests.pop_front(),
            |command| admission.admit(command),
            |result| {
                visible = result;
                feedback.push(result);
            },
        );
        assert!(requests.is_empty());
        assert_eq!(
            *admission.events.borrow(),
            [MediaCommand::Play, MediaCommand::Pause],
            "Pause must still reach real admission"
        );
        assert!(!view.get_transport_stoppable());
        assert_eq!(
            visible,
            Some(CommandAdmission::Full),
            "later Pause success must not hide the rejected Next"
        );
        assert_eq!(feedback, [Some(CommandAdmission::Full)]);
        // A distinct later successful batch can clear the callback feedback.
        snapshot.transport_processed = u64::MAX;
        feedback.clear();
        progress.service(
            &view,
            &snapshot,
            &admission.intent,
            false,
            || None,
            |command| admission.admit(command),
            |result| {
                visible = result;
                feedback.push(result);
            },
        );
        assert_eq!(
            *admission.events.borrow(),
            [MediaCommand::Play, MediaCommand::Pause, MediaCommand::Next]
        );
        assert_eq!(feedback, [None]);
        assert_eq!(visible, None);
    });
}
