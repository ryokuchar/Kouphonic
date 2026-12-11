//! Actual MainWindow/footer, collection router and Application with deterministic
//! generated WAV/output only. No native window, client or endpoint is opened.
#[path = "source_recovery_root.rs"]
mod source_recovery;
use super::super::{
    ContinuousListModel, ContinuousModel, DisplayState, MainWindow,
    collections_binding::Coordinator,
    transport_ui::{TransportIntent, present_transport_snapshot, register_transport_callbacks},
};
use super::update_play_availability;
use crate::{
    application::{
        Application, ApplicationSnapshot, ApplicationState, Command, CommandAdmission,
        QueueCommand, QueueOutcome, QueueTicket,
    },
    collections::{CollectionId, CollectionName, QueueId},
    page::PageStamp,
    pcm, playback,
    playback::device::{DevicePlayback, DeviceState},
    query::TrackId,
    settings,
    test_support::Sandbox,
};
use slint::platform::{
    Platform, PointerEventButton, WindowAdapter, WindowEvent,
    software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
};
use slint::{ComponentHandle, Model, ModelRc};
use std::{
    cell::RefCell,
    rc::Rc,
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant},
};
#[path = "support/application_live_output.rs"]
mod fake_output;

struct Software(Rc<MinimalSoftwareWindow>);
impl Platform for Software {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.0.clone())
    }
}
struct Case {
    app: Option<Rc<Application>>,
    owner: Option<Rc<Coordinator>>,
    view: Option<MainWindow>,
    model: Rc<ContinuousModel>,
    window: Rc<MinimalSoftwareWindow>,
    transport: Rc<RefCell<TransportIntent>>,
    trace: Arc<fake_output::Trace>,
    sandbox: Sandbox,
}
impl Case {
    fn new(label: &str) -> Self {
        let sandbox = Sandbox::new(label);
        let defaults = crate::eq_contract::EqDocument::default();
        let neutral = defaults
            .apply_action(&crate::eq_contract::ProfileAction::SetReplayGainMode {
                profile: defaults.active_profile_id,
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
        let trace = Arc::new(fake_output::Trace::default());
        let sink = trace.clone();
        let app = Rc::new(
            Application::spawn_with_factory(sandbox.paths.clone(), move |engine, request| {
                let sink = sink.clone();
                DevicePlayback::with_output_factory(
                    engine,
                    request.endpoint,
                    Box::new(move |_, generation| {
                        Ok((
                            crate::platform::output_events::Factory::wrap(fake_output::Factory {
                                trace: sink.clone(),
                                generation,
                            }),
                            fake_output::signals(),
                        ))
                    }),
                )
            })
            .unwrap(),
        );
        let window = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
        slint::platform::set_platform(Box::new(Software(window.clone()))).unwrap();
        let view = MainWindow::new().unwrap();
        view.window()
            .set_size(slint::LogicalSize::new(1150.0, 800.0));
        view.set_motion_speed_index(3);
        view.set_shown_scene(view.get_target_scene());
        let model = Rc::new(ContinuousModel::new());
        view.set_rows(ModelRc::from(Rc::new(ContinuousListModel(model.clone()))));
        view.set_song_data(ModelRc::from(model.clone()));
        let owner = Coordinator::attach(&view, app.clone(), model.clone());
        let transport = register_transport_callbacks(
            &view,
            &app,
            &Rc::new(RefCell::new(DisplayState::default())),
        );
        view.show().unwrap();
        let mut case = Self {
            app: Some(app),
            owner: Some(owner),
            view: Some(view),
            model,
            window,
            transport,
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
            let frames = 48000u32 * 5;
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
            case.wait(|s| s.import.request_id > prior && s.import.finished() && s.fields.ready());
            let start = Instant::now();
            while case.view().get_field_data().row_count() != id as usize {
                case.turn();
                assert!(
                    start.elapsed() < Duration::from_secs(15),
                    "Dynamic footer fixture table did not load"
                );
            }
        }
        case
    }
    fn app(&self) -> &Application {
        self.app.as_ref().unwrap()
    }
    fn view(&self) -> &MainWindow {
        self.view.as_ref().unwrap()
    }
    fn snapshot(&self) -> ApplicationSnapshot {
        let began = Instant::now();
        loop {
            if let Some(s) = self.app().snapshot() {
                return s;
            }
            assert!(began.elapsed() < Duration::from_secs(10));
            std::thread::yield_now();
        }
    }
    fn turn(&mut self) {
        if let Some(s) = self.app().snapshot() {
            let view = self.view();
            view.set_ready(s.state == ApplicationState::Ready);
            let pages = if s.viewport_pages.is_empty() {
                s.page.as_slice()
            } else {
                &s.viewport_pages
            };
            if !view.get_field_table_mode() {
                view.invoke_retire_table_presses();
                self.model
                    .update(
                        s.count,
                        PageStamp {
                            query_generation: s.query_generation,
                            db_generation: s.database_generation,
                        },
                        pages,
                        [0, 128],
                    )
                    .unwrap();
            }
            self.owner.as_ref().unwrap().present(view, &s);
            present_transport_snapshot(view, &s, &self.transport);
            view.set_transport_blocked(
                s.sources.removing
                    || s.playback.as_ref().is_some_and(|p| {
                        matches!(
                            p.state,
                            DeviceState::StoppingIO | DeviceState::Closing | DeviceState::Closed
                        )
                    }),
            );
            update_play_availability(view, &s, false);
        }
        slint::platform::update_timers_and_animations();
        std::thread::yield_now();
    }
    fn wait(&mut self, condition: impl Fn(&ApplicationSnapshot) -> bool) -> ApplicationSnapshot {
        let began = Instant::now();
        loop {
            self.turn();
            let s = self.snapshot();
            if condition(&s) {
                self.turn();
                return s;
            }
            assert!(
                began.elapsed() < Duration::from_secs(20),
                "Footer fixture did not settle: {s:?}"
            );
            assert_ne!(s.state, ApplicationState::Error, "{s:?}");
        }
    }
    fn command(&mut self, make: impl Fn() -> Command) {
        let began = Instant::now();
        loop {
            match self.app().try_command(make()) {
                Ok(()) => return,
                Err(CommandAdmission::Busy | CommandAdmission::Full) => self.turn(),
                Err(error) => panic!("Unexpected setup admission: {error:?}"),
            }
            assert!(began.elapsed() < Duration::from_secs(10));
        }
    }
    fn queue(&mut self, make: impl Fn() -> QueueCommand) -> QueueTicket {
        let began = Instant::now();
        let ticket = loop {
            match self.app().try_queue_command(make()) {
                Ok(ticket) => break ticket,
                Err(CommandAdmission::Busy | CommandAdmission::Full) => self.turn(),
                Err(error) => panic!("Unexpected queue setup admission: {error:?}"),
            }
            assert!(began.elapsed() < Duration::from_secs(10));
        };
        self.wait(|s| {
            s.queues
                .acknowledgment
                .is_some_and(|a| a.ticket == ticket && a.outcome == QueueOutcome::Completed)
                && !s.queues.busy
        });
        ticket
    }
    fn create(&mut self, tracks: &[i64]) -> QueueId {
        self.queue(|| QueueCommand::Create(CollectionName::new("Footer queue").unwrap()));
        let id = self
            .snapshot()
            .queues
            .rows
            .iter()
            .find_map(|r| match r.stamp.id {
                CollectionId::Queue(id) if r.name.as_ref() == "Footer queue" => Some(id),
                _ => None,
            })
            .unwrap();
        for track in tracks {
            let stamp = self
                .snapshot()
                .queues
                .rows
                .iter()
                .find(|r| r.stamp.id == CollectionId::Queue(id))
                .unwrap()
                .stamp;
            self.queue(|| QueueCommand::Append {
                stamp,
                track: TrackId::new(*track).unwrap(),
            });
        }
        self.queue(|| QueueCommand::Select(id));
        self.wait(|s| {
            s.queues.selected == Some(id)
                && !s.queues.busy
                && s.queues.rows.iter().any(|r| {
                    r.stamp.id == CollectionId::Queue(id) && r.count == Some(tracks.len() as u64)
                })
        });
        id
    }
    fn library_selection(&mut self, track: i64) {
        let track = TrackId::new(track).unwrap();
        let began = Instant::now();
        if self.view().get_field_table_mode() {
            // The current packed frontend has no legacy Application page.
            // Select the requested stable ID through its real keyboard owner,
            // which captures and admits the full current field projection.
            let index = loop {
                self.turn();
                let ready = self.view().get_fields_available()
                    && self.view().get_track_viewport_active()
                    && !self.view().get_collection_busy();
                let index = ready
                    .then(|| {
                        self.owner
                            .as_ref()
                            .unwrap()
                            .table
                            .visible
                            .borrow()
                            .iter()
                            .find(|row| row.track == track)
                            .map(|row| row.index)
                    })
                    .flatten();
                if let Some(index) = index {
                    break index;
                }
                assert!(
                    began.elapsed() < Duration::from_secs(10),
                    "Current field row did not become available"
                );
            };
            self.view().invoke_table_keyboard_request(
                index as i32,
                2,
                self.view().get_table_scope(),
                self.view().get_table_display(),
            );
            self.wait(|s| s.selected == Some(track));
            return;
        }
        loop {
            let s = self.snapshot();
            if let Ok(ticket) = self.app().begin_row(false)
                && self
                    .app()
                    .try_row(
                        ticket,
                        track,
                        PageStamp {
                            query_generation: s.query_generation,
                            db_generation: s.database_generation,
                        },
                    )
                    .is_ok()
            {
                break;
            }
            assert!(began.elapsed() < Duration::from_secs(10));
            self.turn();
        }
        self.wait(|s| s.selected == Some(track));
    }
    fn click_footer(&mut self) {
        self.turn();
        self.window.request_redraw();
        self.window.draw_if_needed(|r| {
            let size = self.window.size();
            let mut pixels =
                vec![slint::Rgb8Pixel::default(); size.width as usize * size.height as usize];
            r.render(&mut pixels, size.width as usize);
        });
        let position = slint::LogicalPosition::new(
            self.view().get_dock_play_center_x(),
            self.view().get_dock_play_center_y(),
        );
        self.view()
            .window()
            .dispatch_event(WindowEvent::PointerPressed {
                position,
                button: PointerEventButton::Left,
            });
        self.view()
            .window()
            .dispatch_event(WindowEvent::PointerReleased {
                position,
                button: PointerEventButton::Left,
            });
    }
    fn playing(&mut self, track: i64) -> ApplicationSnapshot {
        self.wait(|s| {
            s.queues.target == Some(TrackId::new(track).unwrap())
                && s.playback
                    .as_ref()
                    .is_some_and(|p| p.state == DeviceState::Playing)
                && self::settled(s)
        })
    }
    fn close(&mut self) {
        if self.app.is_none() {
            return;
        }
        self.trace.release.store(true, Ordering::Release);
        self.view().set_closing(true);
        self.owner.as_ref().unwrap().begin_close(self.view());
        let began = Instant::now();
        while !self.owner.as_ref().unwrap().close_ready() {
            self.turn();
            assert!(began.elapsed() < Duration::from_secs(20));
        }
        self.app().request_close();
        while !self.app().is_finished() {
            self.turn();
            assert!(began.elapsed() < Duration::from_secs(20));
        }
        self.model.clear_pages();
        let view = self.view.take().unwrap();
        view.set_rows(ModelRc::default());
        view.set_song_data(ModelRc::default());
        view.hide().unwrap();
        drop(view);
        let owner = self.owner.take().unwrap();
        assert!(owner.finish_renderer_retirement());
        drop(owner);
        Rc::try_unwrap(self.app.take().unwrap())
            .ok()
            .expect("Original Application UI owners")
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
    }
}
impl Drop for Case {
    fn drop(&mut self) {
        self.close();
    }
}
fn settled(s: &ApplicationSnapshot) -> bool {
    !s.queues.busy
        && s.transport_ack
            .is_some_and(|a| s.transport_settled(a.ticket))
}

#[test]
fn footer_queue_stopped_without_library_selection_starts_first_member() {
    let mut f = Case::new("footer-stopped");
    let queue = f.create(&[1, 2]);
    f.wait(|s| {
        s.playback
            .as_ref()
            .is_some_and(|p| p.state == DeviceState::Stopped)
            && !s.queues.busy
    });
    assert!(f.snapshot().selected.is_none());
    assert_eq!(f.snapshot().queues.target, Some(TrackId::new(1).unwrap()));
    assert!(f.view().get_dock_play_enabled());
    f.click_footer();
    let s = f.playing(1);
    assert_eq!(s.queues.selected, Some(queue));
    assert!(!s.queues.rows.iter().any(|r| r.temporary));
    assert!(f.trace.active.load(Ordering::Acquire) > 0);
    f.close();
}
#[test]
fn footer_queue_ignores_unrelated_library_row_and_keeps_queue_identity() {
    let mut f = Case::new("footer-unrelated");
    let queue = f.create(&[1]);
    f.library_selection(2);
    assert!(f.view().get_dock_play_enabled());
    f.click_footer();
    let s = f.playing(1);
    assert_eq!(s.queues.selected, Some(queue));
    assert_eq!(s.selected, Some(TrackId::new(2).unwrap()));
    assert!(!s.queues.rows.iter().any(|r| r.temporary));
    f.close();
}
#[test]
fn footer_queue_paused_resumes_saved_current_and_position() {
    let mut f = Case::new("footer-paused");
    let queue = f.create(&[1, 2]);
    f.click_footer();
    f.playing(1);
    f.command(|| Command::Next);
    f.wait(|s| {
        s.queues
            .current
            .is_some_and(|m| m.track == TrackId::new(2).unwrap())
            && s.playback
                .as_ref()
                .is_some_and(|p| p.state == DeviceState::Playing && p.played_position_frames >= 480)
            && !s.queues.busy
    });
    f.click_footer();
    let paused = f.wait(|s| {
        s.playback
            .as_ref()
            .is_some_and(|p| p.state == DeviceState::Paused)
            && !s.queues.busy
    });
    assert!(paused.playback.as_ref().unwrap().position_frames >= 480);
    assert!(f.view().get_dock_play_enabled());
    f.click_footer();
    let resumed = f.playing(2);
    assert_eq!(resumed.queues.selected, Some(queue));
    assert!(
        resumed.playback.as_ref().unwrap().position_frames
            >= paused.playback.unwrap().position_frames
    );
    assert!(!resumed.queues.rows.iter().any(|r| r.temporary));
    f.close();
}
#[test]
fn footer_queue_empty_blocks_library_highlight_and_unselected_root_stays_disabled() {
    let mut f = Case::new("footer-empty");
    assert!(f.snapshot().queues.selected.is_none());
    assert!(!f.view().get_dock_play_enabled());
    let before = f.snapshot().transport_processed;
    f.click_footer();
    assert_eq!(f.snapshot().transport_processed, before);
    let queue = f.create(&[]);
    f.library_selection(2);
    assert!(f.snapshot().queues.target.is_none());
    assert!(!f.view().get_dock_play_enabled());
    let before = f.snapshot().transport_processed;
    f.click_footer();
    for _ in 0..5 {
        f.turn();
    }
    assert_eq!(f.snapshot().transport_processed, before);
    assert!(f.transport.borrow().pending.is_none());
    assert_eq!(f.snapshot().queues.selected, Some(queue));
    assert!(f.trace.sessions.lock().unwrap().is_empty());
    f.close();
}

#[test]
fn composed_switch_import_failed_ack_visible_retry_stop_close() {
    use super::super::transport_ui::{GainIntent, present_error_snapshot};
    use slint::Model;
    use std::cell::Cell;
    // Capture value identities only: retaining an old model across project()
    // would also retain its charged notification projection generation.
    let notification_identity = |view: &MainWindow, text: &str| {
        let rows = view.get_notification_rows();
        let all: Vec<_> = (0..rows.row_count()).filter_map(|index| rows.row_data(index)).collect();
        let matching: Vec<_> = all.iter().filter(|row| row.text.as_str() == text).collect();
        assert_eq!(
            matching.len(),
            1,
            "Expected one exact notification occurrence: {text:?}; actual: {:?}",
            all.iter().map(|row| row.text.as_str()).collect::<Vec<_>>()
        );
        let row = &matching[0];
        assert!(
            row.error,
            "The actionable rejection must retain error severity"
        );
        assert!(!row.id.is_empty() && !row.generation.is_empty());
        (row.id.to_string(), row.generation.to_string())
    };
    let mut f = Case::new("root-switch-import-recovery");
    let a = f.create(&[1]);
    f.queue(|| QueueCommand::Create(CollectionName::new("Switch B").unwrap()));
    let b_stamp = f
        .snapshot()
        .queues
        .rows
        .iter()
        .find(|r| r.name.as_ref() == "Switch B")
        .unwrap()
        .stamp;
    let CollectionId::Queue(b) = b_stamp.id else {
        panic!()
    };
    f.queue(|| QueueCommand::Append {
        stamp: b_stamp,
        track: TrackId::new(2).unwrap(),
    });
    f.wait(|s| s.queues.selected == Some(a) && !s.queues.busy);
    f.click_footer();
    f.playing(1);
    f.wait(|s| {
        s.playback
            .as_ref()
            .is_some_and(|p| p.played_position_frames >= 480)
    });
    f.command(|| Command::Pause);
    let paused = f.wait(|s| {
        !s.queues.busy
            && s.playback.as_ref().is_some_and(|p| {
                p.state == DeviceState::Paused && p.worker_completed && p.output_stop_acknowledged
            })
    });
    let frame_a = paused.playback.unwrap().position_frames;
    assert!(frame_a > 0);
    let opens_before = f.trace.sessions.lock().unwrap().len();
    let state = RefCell::new(DisplayState::default());
    let gain = RefCell::new(GainIntent::default());
    // Match lifecycle: owner error projects before Coordinator drains queue ACKs.
    let project = |f: &mut Case| {
        let s = f.snapshot();
        present_error_snapshot(f.view(), &s, &state, &gain);
        f.turn();
        // The headless adapter must consume render-model invalidations before
        // the notification owner can admit a replacement projection.
        f.view().window().take_snapshot().unwrap();
        super::super::notification_root::project(f.view());
    };
    let choose_b = |f: &mut Case| {
        f.turn();
        let choices = f.view().get_queue_choices();
        let token = (0..choices.row_count())
            .filter_map(|n| choices.row_data(n))
            .find(|r| r.name.as_str() == "Switch B")
            .unwrap()
            .token;
        let before = f.app().test_latest_command_id();
        f.view()
            .invoke_queue_chosen(token, f.view().get_queue_revision());
        let id = f.app().test_latest_command_id();
        assert!(id > before, "Root choice must actually admit a new command");
        QueueTicket(id)
    };
    // The guard releases on unwind before Case::drop joins the original owner.
    let hold = f.app().test_hold_queue_inspect(b).unwrap();
    let original = choose_b(&mut f);
    let began = Instant::now();
    let (_, captured_revision, operation) = loop {
        project(&mut f);
        if let Some(receipt) = f.app().test_held_queue_inspect() {
            break receipt;
        }
        assert!(began.elapsed() < Duration::from_secs(20));
    };
    assert!(operation > 0);
    let folder = f.sandbox.paths.root().join("empty-switch-import");
    std::fs::create_dir(&folder).unwrap();
    let before_import = f.snapshot().import.request_id;
    f.command(|| Command::Import(folder.clone()));
    let imported =
        f.wait(|s| s.import.request_id > before_import && s.import.finished() && s.import.retired);
    assert_eq!(
        imported.import.status,
        crate::import::ImportStatus::Completed
    );
    assert_eq!(
        (
            imported.import.discovered,
            imported.import.committed,
            imported.import.errors
        ),
        (0, 0, 0)
    );
    assert!(imported.database_generation > captured_revision);
    hold.release();
    let began = Instant::now();
    let rejected = loop {
        project(&mut f);
        let s = f.snapshot();
        if !s.queues.busy
            && s.queues
                .acknowledgment
                .is_some_and(|ack| ack.ticket == original)
        {
            break s;
        }
        assert!(began.elapsed() < Duration::from_secs(20), "{s:?}");
    };
    let ack = rejected.queues.acknowledgment.unwrap();
    assert_eq!(
        (ack.ticket, ack.operation, ack.outcome),
        (original, operation, QueueOutcome::Failed)
    );
    assert_eq!(rejected.queues.selected, Some(a));
    assert!(
        rejected
            .playback
            .as_ref()
            .is_none_or(|p| !matches!(p.state, DeviceState::Playing | DeviceState::Draining))
    );
    assert!(rejected.library_failure.is_none() && rejected.queues.persistence_error.is_none());
    assert_eq!(
        f.trace.sessions.lock().unwrap().len(),
        opens_before,
        "Rejected B cannot open output"
    );
    assert_eq!(f.view().get_queue_selected_name().as_str(), "Footer queue");
    let owner_error = rejected.error.as_deref().unwrap();
    assert!(owner_error.contains(
        "Queue switch input changed; playback was stopped. Select a queue or Play again."
    ));
    present_error_snapshot(f.view(), &rejected, &state, &gain);
    project(&mut f);
    let original_notification = notification_identity(f.view(), owner_error);
    for _ in 0..8 {
        project(&mut f);
        assert_eq!(
            notification_identity(f.view(), owner_error),
            original_notification,
            "Repeated failed-ACK projection must retain the original actionable occurrence"
        );
    }
    eprintln!(
        "ROOT_SWITCH original={} operation={} outcome={:?} selected={} owner_error={owner_error:?} displayed={:?} notice={:?}",
        original.0,
        operation,
        ack.outcome,
        a.get(),
        f.view().get_error_message(),
        f.view().get_queue_notice()
    );
    assert!(!f.view().get_queue_notice().is_empty());
    let newer_error = "A newer frontend action failure";
    super::super::notification_root::report(
        f.view(),
        super::super::notifications::Owner::Feedback,
        newer_error,
    );
    let newer_notification = notification_identity(f.view(), newer_error);
    assert_ne!(
        newer_notification.0, original_notification.0,
        "Independent owners must have distinct notification occurrence IDs"
    );
    for _ in 0..3 {
        project(&mut f);
        assert_eq!(
            notification_identity(f.view(), owner_error),
            original_notification,
            "The newer error cannot erase the original retained rejection"
        );
        assert_eq!(
            notification_identity(f.view(), newer_error),
            newer_notification,
            "An old failed ACK cannot erase or replace the newer occurrence"
        );
    }
    assert_eq!(
        f.view().get_error_message().as_str(),
        newer_error,
        "An old failed ACK cannot overwrite a newer independently owned message"
    );
    eprintln!(
        "ROOT_SWITCH_NOTIFICATION_ROWS original={original_notification:?} newer={newer_notification:?}"
    );
    let retry = choose_b(&mut f);
    assert_ne!(retry, original);
    let completed = f.wait(|s| {
        !s.queues.busy
            && s.queues.selected == Some(b)
            && s.queues
                .acknowledgment
                .is_some_and(|ack| ack.ticket == retry && ack.outcome == QueueOutcome::Completed)
    });
    assert!(
        completed
            .playback
            .as_ref()
            .is_none_or(|p| !matches!(p.state, DeviceState::Playing | DeviceState::Draining))
    );
    assert_eq!(f.view().get_queue_selected_name().as_str(), "Switch B");
    f.click_footer();
    f.playing(2);
    f.wait(|s| {
        s.playback
            .as_ref()
            .is_some_and(|p| p.played_position_frames >= 480)
    });
    f.command(|| Command::Gain(0.37));
    f.wait(|s| s.gain == 0.37);
    f.command(|| Command::Stop);
    f.wait(|s| {
        !s.queues.busy
            && s.playback.as_ref().is_some_and(|p| {
                p.state == DeviceState::Stopped
                    && p.worker_completed
                    && p.output_stop_acknowledged
                    && p.position_frames == 0
            })
    });
    let stop = Cell::new(false);
    let began = Instant::now();
    while !f.app().is_finished() {
        super::super::lifecycle::wake_composed_close(
            f.view(),
            f.app(),
            f.owner.as_ref().unwrap(),
            &stop,
        );
        f.turn();
        assert!(began.elapsed() < Duration::from_secs(20));
    }
    assert!(stop.get());
    assert!(f.snapshot().shutdown_error.is_none());
    f.close();
    drop(hold);
    assert_eq!(
        settings::load_settings(&f.sandbox.paths)
            .unwrap()
            .volume_percent,
        37
    );
    let db = crate::database::Database::open(f.sandbox.paths.clone()).unwrap();
    let catalog = db.queue_catalog().unwrap();
    let old = catalog
        .iter()
        .find(|r| r.stamp.id == CollectionId::Queue(a))
        .unwrap();
    let new = catalog
        .iter()
        .find(|r| r.stamp.id == CollectionId::Queue(b))
        .unwrap();
    let old_cursor = db.queue_cursor(old.stamp).unwrap().unwrap();
    let new_cursor = db.queue_cursor(new.stamp).unwrap().unwrap();
    assert_eq!(
        (old_cursor.track, old_cursor.consumed_frames),
        (TrackId::new(1).unwrap(), frame_a)
    );
    assert_eq!(
        (new_cursor.track, new_cursor.consumed_frames),
        (TrackId::new(2).unwrap(), 0)
    );
    db.close().unwrap();
    eprintln!(
        "ROOT_SWITCH_SUFFIX retry={} stop=true close=true volume=37 sql_cursors=true",
        retry.0
    );
}
