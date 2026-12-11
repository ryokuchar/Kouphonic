//! Real composed close/projection with original Application/SQL/decoder owners.
//! Generated PCM and deterministic output only; no desktop/audio endpoint.
use super::*;
use crate::application::{CommandAdmission, QueueCommand, QueueOutcome};
use crate::collections::{CollectionId, CollectionName, QueueId};
use crate::playback::device::{DevicePlayback, DeviceSnapshot};
use crate::{pcm, playback, settings, test_support::Sandbox};
use std::{
    sync::{Arc, atomic::Ordering},
    time::Instant,
};
#[path = "support/application_live_output.rs"]
mod output;

fn spawn(sandbox: &Sandbox, trace: Arc<output::Trace>) -> Rc<Application> {
    Rc::new(
        Application::spawn_with_factory(sandbox.paths.clone(), move |engine, request| {
            let trace = trace.clone();
            DevicePlayback::with_output_factory(
                engine,
                request.endpoint,
                Box::new(move |_, generation| {
                    Ok((
                        crate::platform::output_events::Factory::wrap(output::Factory {
                            trace: trace.clone(),
                            generation,
                        }),
                        output::signals(),
                    ))
                }),
            )
        })
        .unwrap(),
    )
}
struct Case {
    app: Rc<Application>,
    owner: Rc<Collections>,
    view: MainWindow,
    model: Rc<ContinuousModel>,
    trace: Arc<output::Trace>,
    sandbox: Sandbox,
}
impl Case {
    fn new() -> Self {
        let sandbox = Sandbox::new("queue-cursor-ui");
        let document = crate::eq_contract::EqDocument::default();
        let neutral = document
            .apply_action(&crate::eq_contract::ProfileAction::SetReplayGainMode {
                profile: document.active_profile_id,
                mode: crate::eq_contract::ReplayGainMode::Disabled,
            })
            .unwrap();
        settings::save_settings(
            &sandbox.paths,
            &settings::Settings {
                eq: neutral,
                ..Default::default()
            },
        )
        .unwrap();
        let trace = Arc::new(output::Trace::default());
        let app = spawn(&sandbox, trace.clone());
        let view = super::super::tests::isolated_component();
        let model = Rc::new(ContinuousModel::new());
        let owner = Collections::attach(&view, app.clone(), model.clone());
        let mut case = Self {
            app,
            owner,
            view,
            model,
            trace,
            sandbox,
        };
        case.wait(|s| s.state == ApplicationState::Ready && s.fields.ready() && !s.queues.busy);
        for id in 1..=2 {
            let path = case
                .sandbox
                .paths
                .root()
                .join(format!("generated-{id}.wav"));
            let frames = 240_000u32;
            let mut bytes = b"RIFF".to_vec();
            bytes.extend((36 + frames * 4).to_le_bytes());
            bytes.extend(b"WAVEfmt ");
            bytes.extend(16u32.to_le_bytes());
            bytes.extend(1u16.to_le_bytes());
            bytes.extend(2u16.to_le_bytes());
            bytes.extend(48000u32.to_le_bytes());
            bytes.extend(192000u32.to_le_bytes());
            bytes.extend(4u16.to_le_bytes());
            bytes.extend(16u16.to_le_bytes());
            bytes.extend(b"data");
            bytes.extend((frames * 4).to_le_bytes());
            bytes.resize(44 + frames as usize * 4, 0);
            std::fs::write(&path, bytes).unwrap();
            let prior = case.snapshot().import.request_id;
            case.command(|| Command::Import(path.clone()));
            case.wait(|s| s.import.request_id > prior && s.import.finished() && s.import.retired);
        }
        case
    }
    fn snapshot(&self) -> ApplicationSnapshot {
        let began = Instant::now();
        loop {
            if let Some(snapshot) = self.app.snapshot() {
                return snapshot;
            }
            assert!(began.elapsed() < Duration::from_secs(20), "Snapshot lock did not become available");
            std::thread::yield_now();
        }
    }
    fn turn(&mut self) {
        if let Some(s) = self.app.snapshot() {
            self.owner.present(&self.view, &s);
        }
        slint::platform::update_timers_and_animations();
        std::thread::sleep(Duration::from_millis(1));
    }
    fn wait(&mut self, condition: impl Fn(&ApplicationSnapshot) -> bool) -> ApplicationSnapshot {
        let began = Instant::now();
        loop {
            self.turn();
            let s = self.snapshot();
            if condition(&s) {
                return s;
            }
            assert!(
                began.elapsed() < Duration::from_secs(20),
                "Cursor UI did not settle: {s:?}"
            );
            assert!(s.library_failure.is_none(), "{s:?}");
        }
    }
    fn command(&mut self, command: impl Fn() -> Command) {
        let began = Instant::now();
        loop {
            match self.app.try_command(command()) {
                Ok(()) => return,
                Err(CommandAdmission::Busy | CommandAdmission::Full) => self.turn(),
                result => panic!("{result:?}"),
            }
            assert!(began.elapsed() < Duration::from_secs(10));
        }
    }
    fn queue(&mut self, command: impl Fn() -> QueueCommand) {
        let began = Instant::now();
        let ticket = loop {
            match self.app.try_queue_command(command()) {
                Ok(ticket) => break ticket,
                Err(CommandAdmission::Busy | CommandAdmission::Full) => self.turn(),
                result => panic!("{result:?}"),
            }
            assert!(began.elapsed() < Duration::from_secs(10));
        };
        self.wait(|s| {
            !s.queues.busy
                && s.queues
                    .acknowledgment
                    .is_some_and(|a| a.ticket == ticket && a.outcome == QueueOutcome::Completed)
        });
    }
    fn create(&mut self, name: &str, track: i64) -> QueueId {
        self.queue(|| QueueCommand::Create(CollectionName::new(name).unwrap()));
        let stamp = self
            .snapshot()
            .queues
            .rows
            .iter()
            .find(|r| r.name.as_ref() == name)
            .unwrap()
            .stamp;
        self.queue(|| QueueCommand::Append {
            stamp,
            track: TrackId::new(track).unwrap(),
        });
        let CollectionId::Queue(id) = stamp.id else {
            panic!()
        };
        id
    }
    fn seek_playing_a(&mut self, a: QueueId) -> DeviceSnapshot {
        self.queue(|| QueueCommand::Select(a));
        self.command(|| Command::Play);
        let s = self.wait(|s| {
            !s.queues.busy && s.playback
                .as_ref()
                .is_some_and(|p| p.state == DeviceState::Playing && p.played_position_frames > 0 && p.seek_available)
        });
        let p = s.playback.unwrap();
        self.command(|| Command::Seek {
            seconds: 2.5,
            track: TrackId::new(1).unwrap(),
            generation: p.generation,
            source_session: p.source_session,
        });
        self.wait(|s| {
            s.playback.as_ref().is_some_and(|p| {
                p.state == DeviceState::Playing
                    && p.played_position_frames > 120_000
                    && p.requested_position_frames.is_none()
            })
        })
        .playback
        .unwrap()
    }
    fn pause(&mut self) -> DeviceSnapshot {
        self.command(|| Command::Pause);
        self.wait(|s| {
            s.seek_action.is_some() && s.playback.as_ref().is_some_and(|p| {
                p.state == DeviceState::Paused && p.output_stop_acknowledged
                    && p.worker_completed && p.seek_available
            })
        })
        .playback
        .unwrap()
    }
    fn close_and_reopen(mut self) -> DeviceSnapshot {
        let acknowledged = Cell::new(false);
        self.trace.release.store(true, Ordering::Release);
        self.view.set_closing(true);
        let began = Instant::now();
        loop {
            request_composed_close(&self.view, &self.app, &self.owner, &acknowledged);
            self.turn();
            if acknowledged.get() && self.owner.close_ready() {
                break;
            }
            assert!(began.elapsed() < Duration::from_secs(20));
        }
        // Repeated close polls must not enqueue another positional control.
        let authority = self.snapshot().transport_processed;
        request_composed_close(&self.view, &self.app, &self.owner, &acknowledged);
        assert_eq!(self.snapshot().transport_processed, authority);
        self.app.request_close();
        while !self.app.is_finished() {
            self.turn();
            assert!(began.elapsed() < Duration::from_secs(20));
        }
        self.model.clear_pages();
        self.view.set_rows(ModelRc::default());
        self.view.set_song_data(ModelRc::default());
        self.view.hide().unwrap();
        drop(self.view);
        assert!(self.owner.finish_renderer_retirement());
        drop(self.owner);
        drop(self.model);
        Rc::try_unwrap(self.app)
            .ok()
            .expect("Original application owner")
            .join()
            .unwrap();
        assert_eq!(self.trace.active.load(Ordering::Acquire), 0);
        assert!(
            self.trace
                .sessions
                .lock()
                .unwrap()
                .iter()
                .all(|s| s.lock().unwrap().closed)
        );
        let app = spawn(&self.sandbox, self.trace.clone());
        let began = Instant::now();
        let restored = loop {
            if let Some(s) = app.snapshot() {
                assert!(s.error.is_none(), "{s:?}");
                if s.queues.restored && !s.queues.busy {
                    break s.playback.unwrap();
                }
            }
            assert!(began.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(1));
        };
        app.request_close();
        while !app.is_finished() {
            std::thread::sleep(Duration::from_millis(1));
            assert!(began.elapsed() < Duration::from_secs(20));
        }
        Rc::try_unwrap(app).ok().unwrap().join().unwrap();
        assert_eq!(self.trace.active.load(Ordering::Acquire), 0);
        restored
    }
}

#[test]
fn paused_position_root_settled_seek_keeps_consumed_history_and_resume_target() {
    let mut f = Case::new();
    let a = f.create("Logical paused target", 1);
    f.seek_playing_a(a);
    let paused = f.pause();
    let opens = f.trace.sessions.lock().unwrap().len();
    f.command(|| Command::Seek {
        seconds: 1.0,
        track: TrackId::new(1).unwrap(),
        generation: paused.generation,
        source_session: paused.source_session,
    });
    let accepted = f.wait(|s| {
        s.playback.as_ref().is_some_and(|p| {
            p.state == DeviceState::Paused
                && p.output_stop_acknowledged
                && p.worker_completed
                && p.requested_position_frames == Some(48_000)
        })
    });
    let p = accepted.playback.as_ref().unwrap();
    assert_eq!(p.played_position_frames, paused.played_position_frames);
    assert_eq!(p.position_frames, paused.position_frames);
    assert_eq!(p.submitted_content_frames, paused.submitted_content_frames);
    assert_eq!(f.trace.sessions.lock().unwrap().len(), opens);
    assert_eq!(f.trace.active.load(Ordering::Acquire), 0);
    let mut labels = LabelProjection::default();
    super::super::presentation::present_status(&f.view, &accepted, &mut labels);
    present_time_cached(&f.view, &accepted, &mut labels);
    let observed = (
        f.view.get_status(),
        f.view.get_elapsed_label(),
        f.view.get_position(),
    );
    println!(
        "PAUSED_POSITION raw={} consumed={} requested={:?} status={} elapsed={} slider={} opens={opens}",
        p.position_frames, p.played_position_frames, p.requested_position_frames,
        observed.0, observed.1, observed.2
    );
    // Retire original owners even for the deliberately failing before-image.
    let restored = f.close_and_reopen();
    assert_eq!(restored.position_frames, 48_000);
    assert_eq!(observed.0, "Paused");
    assert_eq!(observed.1, "0:01");
    assert_eq!(observed.2, 1.0);
}

#[test]
fn paused_position_root_cache_gesture_resume_and_stop() {
    use crate::application::PositionPresentation;
    let mut f = Case::new();
    let a = f.create("Paused position cache", 1);
    f.seek_playing_a(a);
    let paused = f.pause();
    f.command(|| Command::Seek {
        seconds: 1.0, track: TrackId::new(1).unwrap(),
        generation: paused.generation, source_session: paused.source_session,
    });
    let accepted = f.wait(|s| s.settled_paused_position() == Some(48_000));
    let mut pending = accepted.clone();
    pending.position_presentation = PositionPresentation::Requested;
    let mut labels = LabelProjection::default();
    super::super::presentation::present_status(&f.view, &pending, &mut labels);
    assert_eq!(f.view.get_status(), "Seeking to 0:01: Paused");
    // Only the authenticated presentation basis changes: raw status key inputs
    // remain identical. The same cache must replace Seeking with settled Paused.
    super::super::presentation::present_status(&f.view, &accepted, &mut labels);
    assert_eq!(f.view.get_status(), "Paused");
    f.view.set_seek_editing(true);
    f.view.set_position(3.0);
    present_time_cached(&f.view, &accepted, &mut labels);
    assert_eq!(f.view.get_position(), 3.0);
    f.view.set_seek_editing(false);
    for _ in 0..4 {
        super::super::presentation::present_status(&f.view, &accepted, &mut labels);
        present_time_cached(&f.view, &accepted, &mut labels);
        assert_eq!(f.view.get_status(), "Paused");
        assert_eq!(f.view.get_elapsed_label(), "0:01");
        assert_eq!(f.view.get_position(), 1.0);
    }
    let opens = f.trace.sessions.lock().unwrap().len();
    f.trace.freeze_consumption.store(true, Ordering::Release);
    f.command(|| Command::Play);
    let resumed = f.wait(|s| s.playback.as_ref().is_some_and(|p| {
        p.state == DeviceState::Playing && p.requested_position_frames.is_none()
    }));
    assert_eq!(resumed.settled_paused_position(), None);
    assert_eq!(resumed.playback.as_ref().unwrap().position_frames, 48_000);
    assert_eq!(f.trace.sessions.lock().unwrap().len(), opens + 1);
    f.trace.freeze_consumption.store(false, Ordering::Release);
    let consumed = f.wait(|s| s.playback.as_ref().is_some_and(|p| p.played_position_frames > 48_000));
    assert_ne!(consumed.playback.as_ref().unwrap().generation, paused.generation);
    f.command(|| Command::Stop);
    let stopped = f.wait(|s| s.playback.as_ref().is_some_and(|p| {
        p.state == DeviceState::Stopped && p.worker_completed && p.position_frames == 0
    }));
    assert_eq!(stopped.settled_paused_position(), None);
    present_time_cached(&f.view, &stopped, &mut labels);
    assert_eq!(f.view.get_elapsed_label(), "0:00");
    assert_eq!(f.close_and_reopen().position_frames, 0);
}

#[test]
fn fcursor05_ui_paused_roundtrip_projection_and_composed_close_reopen() {
    let mut f = Case::new();
    let a = f.create("A", 1);
    let b = f.create("B", 2);
    f.seek_playing_a(a);
    let paused = f.pause();
    f.queue(|| QueueCommand::Select(b));
    f.queue(|| QueueCommand::Select(a));
    let returned = f.snapshot();
    let p = returned.playback.as_ref().unwrap();
    assert_eq!(p.position_frames, paused.position_frames);
    assert_eq!(p.played_position_frames, 0);
    assert!(!p.clock_available);
    let mut labels = LabelProjection::default();
    present_time_cached(&f.view, &returned, &mut labels);
    assert_eq!(f.view.get_elapsed_label(), "0:02");
    assert_eq!(f.view.get_position(), p.position_frames as f32 / 48000.0);
    // Reusing the label cache cannot resurrect a stale consumed counter.
    present_time_cached(&f.view, &returned, &mut labels);
    assert_eq!(f.view.get_elapsed_label(), "0:02");
    let restored = f.close_and_reopen();
    assert_eq!(restored.state, DeviceState::Stopped);
    assert_eq!(restored.position_frames, paused.position_frames);
}
#[test]
fn fcursor05_ui_playing_composed_close_keeps_final_consumed_cursor() {
    let mut f = Case::new();
    let a = f.create("A", 1);
    let playing = f.seek_playing_a(a);
    let restored = f.close_and_reopen();
    assert_eq!(restored.state, DeviceState::Stopped);
    assert!(restored.position_frames >= playing.played_position_frames);
    assert!(restored.position_frames < 240_000);
}
#[test]
fn fcursor05_ui_explicit_stop_then_close_reopen_keeps_zero() {
    let mut f = Case::new();
    let a = f.create("A", 1);
    f.seek_playing_a(a);
    f.pause();
    f.command(|| Command::Stop);
    f.wait(|s| {
        s.playback
            .as_ref()
            .is_some_and(|p| p.state == DeviceState::Stopped && p.worker_completed)
    });
    let restored = f.close_and_reopen();
    assert_eq!(restored.state, DeviceState::Stopped);
    assert_eq!(restored.position_frames, 0);
}
