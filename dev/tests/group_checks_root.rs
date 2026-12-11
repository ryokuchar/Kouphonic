//! Generated DB, actual MainWindow/Application/router/check/capture/action owners.
use super::{tests::latest_snapshot, *};
use crate::database::Database;
use crate::{pcm, playback, settings};
use std::time::{Duration, Instant};
#[path = "support/application_live_output.rs"]
mod retirement_output;

fn fixture(count: usize, unique: bool) -> (crate::test_support::Sandbox, Database) {
    use crate::library_fields::{
        FieldId, FieldRegistry, FieldSnapshot, FieldValue, NativeFamily, NativeSelector,
        SelectedField, ValueOrigin,
    };
    let sandbox = crate::test_support::Sandbox::new("group-root-current-snapshots");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    crate::database::tests::seed(&db, count).unwrap();
    db.close().unwrap();
    // Generated offline observation/initial metadata setup only. Real complete
    // field snapshots below must pass the normal DB13 production admission.
    let connection = rusqlite::Connection::open(sandbox.paths.database_path()).unwrap();
    connection.execute_batch("BEGIN;UPDATE tracks SET file_bytes=0,modified_ns=1;INSERT INTO track_metadata(track_id,revision,attempted_mapping,attempt_status) SELECT id,1,1,2 FROM tracks;COMMIT;").unwrap();
    drop(connection);
    let db = Database::open(sandbox.paths.clone()).unwrap();
    db.install_field_registry(&crate::settings::Settings::default())
        .unwrap();
    let mapping = FieldRegistry::default();
    for index in 0..count {
        let fields = mapping
            .fields
            .iter()
            .map(|field| {
                let texts: Vec<String> = if field.id == FieldId::TITLE {
                    if !unique && index == 2 {
                        vec![]
                    } else {
                        vec![if unique {
                            format!("Title {index:05}")
                        } else {
                            ["B", "A", "", "C"][index].into()
                        }]
                    }
                } else if field.id == FieldId::ARTIST {
                    if unique {
                        vec![format!("Group {:05}", index + 1)]
                    } else {
                        match index {
                            0 => vec!["A".into()],
                            1 => vec!["A".into(), "B".into()],
                            2 => vec!["B".into()],
                            _ => vec![],
                        }
                    }
                } else {
                    vec![]
                };
                SelectedField {
                    id: field.id,
                    values: texts
                        .into_iter()
                        .enumerate()
                        .map(|(ordinal, text)| FieldValue {
                            text,
                            origin: ValueOrigin {
                                family: NativeFamily::Vorbis,
                                selector: NativeSelector::Text {
                                    key: if field.id == FieldId::TITLE {
                                        "TITLE".into()
                                    } else {
                                        "ARTIST".into()
                                    },
                                },
                                id3_version: None,
                                occurrence: ordinal as u32,
                                data_type: None,
                                original_text: None, value_position: None, original_code: None,
                            },
                            typed: None,
                            warnings: vec![],
                        })
                        .collect(),
                }
            })
            .collect();
        assert!(
            db.apply_field_snapshot(
                &crate::database::fields::SnapshotTarget {
                    track: TrackId::new((index + 1) as i64).unwrap(),
                    metadata_revision: 1,
                    object_key: format!("synthetic-{index}").into_bytes(),
                    file_bytes: 0,
                    modified_ns: 1,
                },
                &FieldSnapshot {
                    mapping: mapping.clone(),
                    adapter: crate::library_fields::FIELD_ADAPTER_ID.into(),
                    fields
                },
                &std::sync::atomic::AtomicBool::new(false)
            )
            .unwrap()
        );
    }
    while !db
        .group_population_step(&std::sync::atomic::AtomicBool::new(false))
        .unwrap()
    {}
    (sandbox, db)
}

#[track_caller]
fn until(mut f: impl FnMut() -> bool) {
    let start = Instant::now();
    while !f() {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "Group root timed out"
        );
        slint::platform::update_timers_and_animations();
        std::thread::sleep(Duration::from_millis(1));
    }
}
fn pump(view: &MainWindow, app: &Application, c: &Coordinator) {
    if let Some(s) = app.snapshot() {
        c.present(view, &s);
    }
    assert!(
        c.groups.borrow().blocked().is_none(),
        "Group owner: {:?}",
        c.groups.borrow().blocked()
    );
}
fn append_to_first_playlist(view: &MainWindow, owner: &Coordinator) {
    let row = view.get_picker_playlists().row_data(0).unwrap();
    assert!(row.ready && row.enabled);
    let revision = owner.destination_revision.borrow().clone();
    let tokens = owner.destinations.borrow().page().map(|page| {
        page.rows.iter().map(|row| format!("{}@{revision}", key(row.stamp))).collect::<Vec<_>>()
    });
    assert!(tokens.as_ref().is_some_and(|tokens| tokens.iter().any(|token| token == row.token.as_str())),
        "Displayed token {:?}; current tokens {tokens:?}; displayed revision {:?}", row.token, view.get_picker_playlist_revision());
    let session = view.get_picker_session();
    let request = view.invoke_picker_issue_request(session.clone());
    assert!(!request.is_empty());
    view.invoke_picker_append(
        session,
        crate::ui::DestinationKind::Playlist,
        row.token,
        view.get_picker_playlist_revision(),
        request,
    );
    assert!(
        view.get_picker_pending(),
        "Append was refused: {:?} / {:?}",
        view.get_error_message(),
        view.get_picker_playlist_error(),
    );
}
fn open(app: &Rc<Application>) -> (MainWindow, Rc<Coordinator>) {
    until(|| {
        app.snapshot()
            .is_some_and(|s| s.state == ApplicationState::Ready && s.fields.ready())
    });
    let view = crate::ui::tests::isolated_component();
    view.window().set_size(slint::PhysicalSize::new(1100, 800));
    view.set_ready(true);
    view.set_section(0);
    let c = Coordinator::attach(&view, app.clone(), Rc::new(ContinuousModel::new()));
    until(|| {
        pump(&view, app, &c);
        view.get_fields_available() && !view.get_group_scope().is_empty()
    });
    eprintln!("group test rail admitted");
    view.invoke_group_field("2".into(), view.get_group_scope(), view.get_group_display());
    until(|| {
        pump(&view, app, &c);
        !view.get_group_loading()
            && view.get_group_selection_ready()
            && c.groups.borrow().proof().is_some()
    });
    eprintln!("group test initial proof admitted");
    (view, c)
}
fn check(
    view: &MainWindow,
    app: &Application,
    c: &Coordinator,
    index: usize,
    desired: bool,
    count: u64,
) {
    let row = view.get_group_values().row_data(index).unwrap();
    let selected = latest_snapshot(&app).selected;
    let query = c.fields.query.borrow().clone();
    let display = view.get_group_check_display();
    assert!(!display.is_empty());
    view.invoke_group_checked(row.token.clone(), desired, display);
    until(|| {
        pump(view, app, c);
        c.groups.borrow().checked() == count && c.groups.borrow().proof().is_some()
    });
    assert_eq!(view.get_section(), 5);
    assert_eq!(latest_snapshot(&app).selected, selected);
    assert_eq!(*c.fields.query.borrow(), query);
    assert!(!view.get_group_values().row_data(index).unwrap().selected);
}
fn close(view: MainWindow, app: Rc<Application>, c: Rc<Coordinator>) {
    view.set_closing(true);
    c.begin_close(&view);
    until(|| {
        pump(&view, &app, &c);
        c.close_ready()
    });
    c.stop_continuation();
    app.request_close();
    until(|| app.is_finished());
    let budget = c.fields.budget.clone();
    view.hide().unwrap();
    drop(view);
    assert!(c.finish_renderer_retirement());
    drop(c);
    assert_eq!(budget.used_bytes(), 0);
    Rc::try_unwrap(app).ok().unwrap().join().unwrap();
}

#[test]
fn native_row_probe_title_pointer_before_and_after_playlist_detail_return() {
    use slint::platform::{PointerEventButton, WindowEvent};
    let (sandbox, db) = fixture(6, true);
    let mut playlist = db
        .create_playlist(CollectionName::new("Generated four-member detail").unwrap())
        .unwrap();
    for id in [1, 3, 4, 5] {
        playlist = db
            .append_member(playlist, TrackId::new(id).unwrap())
            .unwrap();
    }
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    until(|| {
        app.snapshot()
            .is_some_and(|s| s.state == ApplicationState::Ready && s.fields.ready())
    });
    let view = crate::ui::tests::isolated_component();
    view.window().set_size(slint::PhysicalSize::new(1250, 875));
    view.set_ready(true);
    view.set_section(0);
    let c = Coordinator::attach(&view, app.clone(), Rc::new(ContinuousModel::new()));
    view.show().unwrap();
    #[cfg(feature = "row-input-diagnostics")]
    let diagnostic_trace = c
        .table
        .diagnostics
        .clone()
        .expect("Test runner must opt into KOUPHONIC_ROW_INPUT_TRACE=1");
    let render = || {
        let _ = view.window().take_snapshot().unwrap();
    };
    let settle_songs = || {
        until(|| {
            pump(&view, &app, &c);
            render();
            view.get_section() == 0
                && c.fields.rows.row_count() == 6
                && c.fields.rows.handle(1).is_some()
                && c.table.selection_ready()
                && c.table.summary_current.get()
                && c.table
                    .visible
                    .borrow()
                    .iter()
                    .any(|r| r.index == 1 && r.checked.is_some())
        });
    };
    let click = |position, button| {
        view.window().dispatch_event(WindowEvent::PointerMoved { position });
        view.window().dispatch_event(WindowEvent::PointerPressed { position, button });
        view.window().dispatch_event(WindowEvent::PointerReleased { position, button });
    };
    let mut captures = Vec::new();
    for phase in ["initial Songs", "detail return"] {
        settle_songs();
        let cell = view.get_song_cells().row_data(1).unwrap_or_default();
        #[cfg(feature = "row-input-diagnostics")]
        {
            use slint::platform::Key;
            let before = diagnostic_trace
                .records()
                .iter()
                .filter(|r| r.kind == 2)
                .count();
            // Independent marker before input: no Title TouchArea callback is needed.
            view.invoke_collection_focus();
            for text in [Key::Control, Key::Shift, Key::F12] {
                view.window()
                    .dispatch_event(WindowEvent::KeyPressed { text: text.into() });
            }
            for text in [Key::F12, Key::Shift, Key::Control] {
                view.window()
                    .dispatch_event(WindowEvent::KeyReleased { text: text.into() });
            }
            assert!(
                diagnostic_trace
                    .records()
                    .iter()
                    .filter(|r| r.kind == 2)
                    .count()
                    > before,
                "Independent diagnostic keyboard marker was not delivered"
            );
        }
        let height = view.get_song_row_height();
        let position = slint::LogicalPosition::new(
            view.get_song_viewport_x() + 2. * height + 20.,
            view.get_song_viewport_y() + view.get_song_scroll_y() + 1.5 * height,
        );
        eprintln!(
            "native row probe {phase}: point={position:?} ready={} fields={} sort={} modal={} busy={} cells={} identity={} cell-ready={} scope={} display={} rows={} viewport-y={} row-height={height}",
            view.get_ready(),
            view.get_fields_available(),
            view.get_sort_pending(),
            view.get_collection_modal(),
            view.get_collection_busy(),
            view.get_song_cells().row_count(),
            cell.identity,
            cell.ready,
            view.get_table_scope(),
            view.get_table_display(),
            c.fields.rows.row_count(),
            view.get_song_viewport_y()
        );
        // A right click on Title prepares its row for the destination picker.
        click(position, PointerEventButton::Right);
        until(|| {
            pump(&view, &app, &c);
            render();
            view.get_destination_picker_open() && view.get_picker_source_ready()
        });
        let capture = c.table.actions.borrow().menu().unwrap();
        assert!(capture.ready, "Original row capture incomplete at {phase}");
        assert_eq!(capture.kind, s::CaptureKind::SingleRow(TrackId::new(2).unwrap()));
        captures.push((capture.token, view.get_table_scope()));
        assert!(view.get_collection_modal());
        let panel = view.get_picker_surface_rect();
        assert!(panel.y > 2.);
        click(slint::LogicalPosition::new(panel.x + panel.width / 2., 1.), PointerEventButton::Left);
        until(|| {
            pump(&view, &app, &c);
            c.table.actions.borrow().menu().is_none()
                && c.table.selection_ready()
                && !view.get_collection_modal()
                && c.interaction_close_ready()
        });
        if phase == "initial Songs" {
            // Controlled software scale, never an OS DPI setting change.
            view.window()
                .dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 1.25 });
            // MinimalSoftwareWindow needs its resize after the scale event,
            // just as the native backend supplies the new client dimensions.
            view.window().set_size(slint::LogicalSize::new(1000., 700.));
            view.invoke_navigate(1);
            until(|| {
                pump(&view, &app, &c);
                render();
                view.get_playlist_rows().row_count() == 1
            });
            view.invoke_playlist_opened(
                view.get_playlist_rows().row_data(0).unwrap().token,
                view.get_playlist_revision(),
            );
            until(|| {
                pump(&view, &app, &c);
                render();
                view.get_section() == 4
                    && view.get_detail_available()
                    && c.fields.rows.row_count() == 4
                    && c.table.selection_ready()
            });
            view.invoke_group_field("1".into(), view.get_group_scope(), view.get_group_display());
        }
    }
    #[cfg(feature = "row-input-diagnostics")]
    let diagnostic_negative = {
        let p = crate::ui::SongPress {
            valid: true,
            identity: "t:2".into(),
            scope: view.get_table_scope(),
            display: view.get_table_display(),
            index: 1,
            action: 1,
            ..Default::default()
        };
        view.set_collection_busy(true);
        let refused = view.invoke_table_press_begin(p.clone()).is_empty();
        view.set_collection_busy(false);
        let ticket = view.invoke_table_press_begin(p.clone());
        TableBinding::retire_before(&view);
        let retired = !view.invoke_table_press_consume(ticket.clone(), p).valid;
        (refused, !ticket.is_empty(), retired)
    };
    close(view, app, c);
    #[cfg(feature = "row-input-diagnostics")]
    {
        let rows = diagnostic_trace.records();
        for kind in [2, 11, 20, 21, 40, 42, 43, 44, 99] {
            assert!(
                rows.iter().any(|r| r.kind == kind),
                "Missing diagnostic phase {kind}"
            );
        }
        assert!(
            rows.iter().any(|r| r.kind == 44 && r.values[1] != 0),
            "No actual original worker Reply ID"
        );
        assert!(rows.windows(2).all(|w| w[0].sequence < w[1].sequence));
        assert!(
            rows.iter()
                .any(|r| r.kind == 13
                    && r.values[2] == crate::ui::row_input_diagnostics::float(1.25)),
            "Actual Slint scale missing from trace"
        );
        assert_eq!(diagnostic_negative, (true, true, true));
        assert!(
            rows.iter()
                .any(|r| r.kind == 10 && r.values[0] & (1 << 8) != 0),
            "Busy refusal reason missing"
        );
    }
    assert_ne!(captures[0].0, captures[1].0);
    assert_ne!(captures[0].1, captures[1].1);
}

fn atomic_notifications_with_group_capture(
    view: &MainWindow,
    app: &Rc<Application>,
) -> Vec<(usize, f32, f32, f32)> {
    use crate::ui::{notification_root as root, notifications::Owner};
    root::register(view, app);
    view.show().unwrap(); // MinimalSoftwareWindow; no desktop surface.
    let mut metrics = Vec::new();
    for count in [1, 4, 8] {
        for (index, owner) in [
            Owner::Source,
            Owner::Audio,
            Owner::Metadata,
            Owner::Lyrics,
            Owner::Artwork,
            Owner::Library,
            Owner::Fields,
            Owner::Feedback,
        ]
        .into_iter()
        .take(count)
        .enumerate()
        {
            root::report(
                view,
                owner,
                format!("Group capture notification {count}/{index} 音楽"),
            );
            let _ = view.window().take_snapshot().unwrap();
            root::project(view);
        }
        for _ in 0..6 {
            slint::platform::update_timers_and_animations();
            let _ = view.window().take_snapshot().unwrap();
            root::project(view);
        }
        assert_eq!(view.get_notification_rows().row_count(), count);
        let before_height = view.get_notification_stack_height();
        let id = view.get_notification_rows().row_data(0).unwrap().id;
        view.invoke_notification_dismiss(id);
        assert_eq!(view.get_notification_rows().row_count(), count - 1);
        let first = view.window().take_snapshot().unwrap();
        let first_height = view.get_notification_stack_height();
        for _ in 0..6 {
            slint::platform::update_timers_and_animations();
            let _ = view.window().take_snapshot().unwrap();
        }
        let settled = view.window().take_snapshot().unwrap();
        let settled_height = view.get_notification_stack_height();
        eprintln!(
            "group modal Dismiss {count}: {before_height} -> {first_height} -> {settled_height}"
        );
        metrics.push((count, before_height, first_height, settled_height));
        if let Some(directory) = std::env::var_os("KOUPHONIC_BULK_QA_DIR") {
            std::fs::create_dir_all(&directory).unwrap();
            for (phase, frame) in [("first", &first), ("settled", &settled)] {
                image::save_buffer(
                    std::path::Path::new(&directory)
                        .join(format!("group-modal-dismiss-{count}-{phase}.png")),
                    frame.as_bytes(),
                    frame.width(),
                    frame.height(),
                    image::ColorType::Rgba8,
                )
                .unwrap();
            }
        }
        while view.get_notification_rows().row_count() != 0 {
            let id = view.get_notification_rows().row_data(0).unwrap().id;
            view.invoke_notification_dismiss(id);
            let _ = view.window().take_snapshot().unwrap();
            root::project(view);
        }
    }
    metrics
}

#[test]
fn bulk_integration_root_play_shuffle_original_ack_and_output_close() {
    use crate::application::Command;
    use crate::playback::device::{DevicePlayback, DeviceState};
    use std::sync::atomic::Ordering;
    let sandbox = crate::test_support::Sandbox::new("group-root-generated-play");
    let defaults = crate::eq_contract::EqDocument::default();
    let eq = defaults
        .apply_action(&crate::eq_contract::ProfileAction::SetReplayGainMode {
            profile: defaults.active_profile_id,
            mode: crate::eq_contract::ReplayGainMode::Disabled,
        })
        .unwrap();
    crate::settings::save_settings(
        &sandbox.paths,
        &crate::settings::Settings {
            eq,
            ..Default::default()
        },
    )
    .unwrap();
    let music = crate::import::tests::music(&sandbox);
    for (index, title, artist) in [(1, "Z", "A"), (2, "A", "B"), (3, "M", "B")] {
        let frames = 48000u32;
        let mut bytes = b"RIFF".to_vec();
        bytes.extend(0u32.to_le_bytes());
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
        let mut info = b"INFO".to_vec();
        for (key, value) in [(b"INAM", title), (b"IART", artist)] {
            info.extend(key);
            let size = value.len() + 1;
            info.extend((size as u32).to_le_bytes());
            info.extend(value.as_bytes());
            info.push(0);
            if !size.is_multiple_of(2) {
                info.push(0);
            }
        }
        bytes.extend(b"LIST");
        bytes.extend((info.len() as u32).to_le_bytes());
        bytes.extend(info);
        let riff = bytes.len() as u32 - 8;
        bytes[4..8].copy_from_slice(&riff.to_le_bytes());
        std::fs::write(music.join(format!("generated-{index}.wav")), bytes).unwrap();
    }
    let trace = Arc::new(retirement_output::Trace::default());
    let sink = trace.clone();
    let app = Rc::new(
        Application::spawn_with_factory(sandbox.paths.clone(), move |engine, request| {
            let sink = sink.clone();
            DevicePlayback::with_output_factory(
                engine,
                request.endpoint,
                Box::new(move |_, generation| {
                    Ok((
                        crate::platform::output_events::Factory::wrap(retirement_output::Factory {
                            trace: sink.clone(),
                            generation,
                        }),
                        retirement_output::signals(),
                    ))
                }),
            )
        })
        .unwrap(),
    );
    until(|| {
        app.snapshot()
            .is_some_and(|s| s.state == ApplicationState::Ready && s.fields.ready())
    });
    app.try_command(Command::Import(music)).unwrap();
    until(|| {
        app.snapshot()
            .is_some_and(|s| s.import.finished() && s.import.retired && s.count == 3)
    });
    let (view, c) = open(&app);
    assert_eq!(c.groups.borrow().total(), Some(2));
    view.invoke_group_all(true, view.get_group_check_display());
    until(|| {
        pump(&view, &app, &c);
        c.groups.borrow().checked() == 2 && view.get_group_bulk_available()
            && view.get_field_actions_current()
    });
    let mut previous_operation = 0;
    for action in [0, 3] {
        assert!(view.get_field_actions_current(),"Fresh bulk intent needs the presented current document");
        view.invoke_group_bulk_action(action, view.get_group_check_display());
        let mut diagnostic=String::new();
        until(|| {
            pump(&view, &app, &c);
            if let Some(snapshot)=app.snapshot() {
            let state=format!("action={action} picker={:?} driver={:?} error={:?} ack={:?} target={:?} selected={:?} current={:?} output={:?} rows={:?}",
                c.interaction.borrow().session().map(|s|s.phase),
                c.action.borrow().as_ref().map(|a|(a.ticket(),a.service_readiness(&app),a.error.clone())),
                c.error_message(),snapshot.queues.acknowledgment,snapshot.queues.target,snapshot.queues.selected,snapshot.queues.current,
                snapshot.playback.as_ref().map(|p|p.state),snapshot.queues.rows.iter().map(|r|(r.stamp,r.temporary,r.count)).collect::<Vec<_>>());
            if state!=diagnostic {eprintln!("BULK_ROOT {state}");diagnostic=state;}
            }
            app.snapshot().is_some_and(|s| {
                c.action.borrow().is_none()
                    && s.queues.acknowledgment.is_some_and(|a| {
                        a.operation > previous_operation
                            && a.outcome == crate::application::QueueOutcome::Completed
                    })
                    && s.playback
                        .as_ref()
                        .is_some_and(|p| p.state == DeviceState::Playing)
                    && s.queues.rows.iter().any(|r| {
                        Some(r.stamp.id) == s.queues.selected.map(CollectionId::Queue)
                            && r.temporary
                            && r.count == Some(3)
                    })
            })
        });
        let snapshot = latest_snapshot(&app);
        if action == 0 {
            // Catalog A precedes B; its title Z still precedes B's A/M members.
            assert_eq!(snapshot.queues.target, Some(TrackId::new(1).unwrap()));
        }
        previous_operation = snapshot.queues.acknowledgment.unwrap().operation;
        until(|| {
            pump(&view, &app, &c);
            // Match the actual shared component's action gate. A compatible
            // complete-document mirror preserves checked pixels while fresh
            // bulk actions are unavailable; direct fixture callbacks must wait.
            view.get_group_bulk_available() && view.get_field_actions_current()
        });
    }
    let selected = latest_snapshot(&app).queues.selected.unwrap();
    close(view, app, c);
    assert_eq!(trace.active.load(Ordering::Acquire), 0);
    assert!(trace.sessions.lock().unwrap().len() >= 2);
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let queue = db
        .collection_summary(CollectionId::Queue(selected))
        .unwrap();
    let mut members: Vec<_> = db
        .membership_page(queue.stamp, None)
        .unwrap()
        .rows
        .iter()
        .map(|r| r.track.get())
        .collect();
    members.sort_unstable();
    assert_eq!(members, vec![1, 2, 3]);
    db.close().unwrap();
}

#[test]
fn bulk_integration_root_offscreen_scope_all_capture_cancel_and_close() {
    let (sandbox, db) = fixture(260, true);
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view, c) = open(&app);
    assert_eq!(c.groups.borrow().total(), Some(260));
    assert_eq!(view.get_group_values().row_count(), 128);
    let old_model = view.get_group_values();
    check(&view, &app, &c, 0, true, 1);
    assert!(old_model.row_data(0).unwrap().checked); // same retained model updated
    let held = c.groups.borrow().proof().unwrap();
    let first =
        kouphonic::query::GroupId::new(old_model.row_data(0).unwrap().token.parse().unwrap())
            .unwrap();
    view.invoke_group_more(view.get_group_scope(), view.get_group_display());
    until(|| {
        pump(&view, &app, &c);
        !view.get_group_loading()
            && c.groups.borrow().proof().is_some()
            && view.get_group_values().row_data(0).unwrap().token
                != old_model.row_data(0).unwrap().token
    });
    assert!(c.groups.borrow_mut().check(first, held, false).is_err());
    check(&view, &app, &c, 0, true, 2);
    view.invoke_group_all(true, view.get_group_check_display());
    let (local, request) = c.groups.borrow_mut().next().unwrap();
    assert!(
        c.groups
            .borrow_mut()
            .accept(local + 1, &g::Response::Done)
            .is_err(),
        "wrong local reply cannot consume original all owner"
    );
    assert!(c.enqueue_proved(
        Client::Groups,
        Route::Groups(local),
        w::Request::GroupsSelection(request),
        c.field_document(),
    ));
    until(|| {
        pump(&view, &app, &c);
        c.groups.borrow().checked() == 260 && c.groups.borrow().proof().is_some()
    });
    view.invoke_group_all(false, view.get_group_check_display());
    until(|| {
        pump(&view, &app, &c);
        c.groups.borrow().checked() == 0 && c.groups.borrow().proof().is_some()
    });
    check(&view, &app, &c, 0, true, 1);
    view.invoke_group_bulk_action(2, view.get_group_check_display());
    until(|| {
        pump(&view, &app, &c);
        view.get_destination_picker_open() && view.get_picker_source_ready()
    });
    assert!(c.groups.borrow().prepared_capture().is_some());
    let dismiss_metrics = atomic_notifications_with_group_capture(&view, &app);
    view.invoke_picker_dismissed(view.get_picker_session());
    until(|| {
        pump(&view, &app, &c);
        c.groups.borrow().capture_idle()
            && c.interaction_close_ready()
            && c.groups.borrow().proof().is_some()
    });
    // Actual navigation leaves and returns to a fresh empty checked scope.
    view.invoke_navigate(2);
    pump(&view, &app, &c);
    view.invoke_navigate(5);
    let mut reentry_turns = 0;
    until(|| {
        pump(&view, &app, &c);
        reentry_turns += 1;
        if reentry_turns == 1000 || reentry_turns == 10000 {
            eprintln!(
                "reentry section={} owner={} field={:?} catalog={:?} wanted={} loading={} ready={} needs={} total={:?} checked={} pending={} error={} group-error={} proof={:?}",
                view.get_section(),
                c.section.get(),
                c.fields.field.get(),
                c.fields.catalog.get(),
                c.fields.catalog_wanted.get(),
                c.fields.browser.borrow().loading,
                c.groups.borrow().ready(),
                c.groups.borrow().needs_catalog(),
                c.groups.borrow().total(),
                c.groups.borrow().checked(),
                c.pending.borrow().len(),
                c.groups.borrow().error,
                view.get_group_error(),
                c.groups.borrow().proof()
            );
        }
        c.groups.borrow().proof().is_some() && c.groups.borrow().checked() == 0
    });
    drop(old_model);
    close(view, app, c);
    for (count, before, first, settled) in dismiss_metrics {
        assert!(before > 0.);
        assert!(
            (first - settled).abs() < 0.01,
            "First notification geometry did not settle immediately at {count}: {first} vs {settled}"
        );
        if count == 1 {
            assert_eq!(first, 0.);
        } else {
            assert!(first > 0. && first <= before);
        }
    }
}

#[test]
fn bulk_integration_root_group_union_playlist_picker_exact_durable_members() {
    let (sandbox, db) = fixture(4, false);
    let target = db
        .create_playlist(CollectionName::new("Combined destination").unwrap())
        .unwrap();
    let target = db.append_member(target, TrackId::new(4).unwrap()).unwrap();
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view, c) = open(&app);
    assert_eq!(view.get_group_values().row_data(0).unwrap().label, "A");
    assert_eq!(view.get_group_values().row_data(1).unwrap().label, "B");
    check(&view, &app, &c, 0, true, 1);
    check(&view, &app, &c, 1, true, 2);
    view.invoke_group_bulk_action(2, view.get_group_check_display());
    until(|| {
        pump(&view, &app, &c);
        view.get_destination_picker_open()
            && view.get_picker_source_ready()
            && view.get_picker_playlists().row_count() == 1
    });
    append_to_first_playlist(&view, &c);
    until(|| {
        pump(&view, &app, &c);
        c.action.borrow().is_none() && !view.get_collection_modal() && c.source.borrow().is_none()
    });
    assert!(
        view.get_playlist_notice().is_empty(),
        "{}",
        view.get_playlist_notice()
    );
    until(|| {
        pump(&view, &app, &c);
        c.groups.borrow().proof().is_some() && view.get_group_bulk_available()
    });
    view.invoke_group_bulk_action(2, view.get_group_check_display());
    until(|| {
        pump(&view, &app, &c);
        view.get_destination_picker_open() && view.get_picker_source_ready()
    });
    let name = "Created union 音楽";
    let session = view.get_picker_session();
    let column = crate::ui::DestinationKind::Playlist;
    view.invoke_picker_draft_edited(session.clone(), column, name.into());
    assert_eq!(view.get_picker_normalized_playlist(), name);
    let request = view.invoke_picker_issue_request(session.clone());
    assert!(!request.is_empty());
    view.invoke_picker_create(session, column, name.into(), request);
    assert!(view.get_picker_pending());
    until(|| {
        pump(&view, &app, &c);
        c.action.borrow().is_none() && !view.get_collection_modal() && c.source.borrow().is_none()
    });
    until(|| {
        pump(&view, &app, &c);
        c.groups.borrow().proof().is_some() && view.get_group_bulk_available()
    });
    view.invoke_group_bulk_action(1, view.get_group_check_display());
    until(|| {
        pump(&view, &app, &c);
        view.get_destination_picker_open() && view.get_picker_source_ready()
    });
    let queue_selection = || {
        let mut selection = None;
        until(|| {
            selection = app.snapshot().map(|snapshot| snapshot.queues.selected);
            selection.is_some()
        });
        selection.unwrap()
    };
    let selected_queue = queue_selection();
    let session = view.get_picker_session();
    let column = crate::ui::DestinationKind::Queue;
    let name = "Queue union 音楽";
    view.invoke_picker_draft_edited(session.clone(), column, name.into());
    let request = view.invoke_picker_issue_request(session.clone());
    assert!(!request.is_empty());
    app.with_collection_commands_held(|| {
        view.invoke_picker_create(session, column, name.into(), request);
        assert!(view.get_picker_pending());
        assert!(c.action.borrow().is_none());
    });
    until(|| {
        pump(&view, &app, &c);
        !view.get_destination_picker_open() && c.source.borrow().is_none()
    });
    assert_eq!(
        queue_selection(),
        selected_queue,
        "creating a user queue does not select it"
    );
    close(view, app, c);
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let current = db.collection_summary(target.id).unwrap().stamp;
    let members = db
        .membership_page(current, None)
        .unwrap()
        .rows
        .iter()
        .map(|r| r.track.get())
        .collect::<Vec<_>>();
    assert_eq!(members, vec![4, 2, 1, 3]);
    let created = db
        .playlist_catalog(None)
        .unwrap()
        .rows
        .into_iter()
        .find(|r| r.name.as_str() == "Created union 音楽")
        .unwrap();
    assert_eq!(
        db.membership_page(created.stamp, None)
            .unwrap()
            .rows
            .iter()
            .map(|r| r.track.get())
            .collect::<Vec<_>>(),
        vec![2, 1, 3]
    );
    let queue = db
        .queue_catalog()
        .unwrap()
        .into_iter()
        .find(|r| r.name.as_str() == "Queue union 音楽")
        .unwrap();
    assert_eq!(
        db.membership_page(queue.stamp, None)
            .unwrap()
            .rows
            .iter()
            .map(|r| r.track.get())
            .collect::<Vec<_>>(),
        vec![2, 1, 3]
    );
    db.close().unwrap();
}

#[test]
fn bulk_integration_root_playlist_add_playlist_self_append_original_source() {
    let (sandbox, db) = fixture(4, false);
    let mut p = db
        .create_playlist(CollectionName::new("Repeated name 音楽").unwrap())
        .unwrap();
    for id in [3, 1] {
        p = db.append_member(p, TrackId::new(id).unwrap()).unwrap();
    }
    let mut q = db
        .create_playlist(CollectionName::new("Repeated name 音楽").unwrap())
        .unwrap();
    for id in [1, 2, 4] {
        q = db.append_member(q, TrackId::new(id).unwrap()).unwrap();
    }
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    until(|| {
        app.snapshot()
            .is_some_and(|s| s.state == ApplicationState::Ready && s.fields.ready())
    });
    let view = crate::ui::tests::isolated_component();
    view.window().set_size(slint::PhysicalSize::new(1100, 800));
    view.set_ready(true);
    view.set_section(1);
    let c = Coordinator::attach(&view, app.clone(), Rc::new(ContinuousModel::new()));
    until(|| {
        pump(&view, &app, &c);
        view.get_playlist_rows().row_count() == 2 && view.get_playlist_selection_ready()
    });
    for (index, count) in [(0, 1), (1, 2)] {
        let row = view.get_playlist_rows().row_data(index).unwrap();
        view.invoke_playlist_checked(row.token, true, view.get_playlist_revision());
        until(|| {
            pump(&view, &app, &c);
            c.selection.borrow().checked_count() == count && view.get_playlist_selection_ready()
        });
    }
    view.invoke_playlist_action(
        PlaylistAction::AddPlaylist,
        view.get_playlist_capture(),
        view.get_playlist_revision(),
        true,
    );
    until(|| {
        pump(&view, &app, &c);
        view.get_destination_picker_open()
            && view.get_picker_source_ready()
            && view.get_picker_playlists().row_count() == 2
    });
    append_to_first_playlist(&view, &c);
    until(|| {
        pump(&view, &app, &c);
        c.action.borrow().is_none() && !view.get_collection_modal() && c.source.borrow().is_none()
    });
    assert!(
        view.get_playlist_notice().is_empty(),
        "{}",
        view.get_playlist_notice()
    );
    close(view, app, c);
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let current = db.collection_summary(p.id).unwrap().stamp;
    let members = db
        .membership_page(current, None)
        .unwrap()
        .rows
        .iter()
        .map(|r| r.track.get())
        .collect::<Vec<_>>();
    assert_eq!(members, vec![3, 1, 2, 4]);
    assert_eq!(
        db.membership_page(db.collection_summary(q.id).unwrap().stamp, None)
            .unwrap()
            .rows
            .iter()
            .map(|r| r.track.get())
            .collect::<Vec<_>>(),
        vec![1, 2, 4]
    );
    db.close().unwrap();
}

#[test]
fn bulk_integration_root_exact_row_action_during_group_all_is_independent() {
    use interaction_actions::DestinationKind;
    let (sandbox, db) = fixture(4, false);
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view, c) = open(&app);
    view.invoke_group_all(true, view.get_group_check_display());
    assert!(c.groups.borrow().selecting());
    let row = view.get_group_values().row_data(0).unwrap();
    view.invoke_group_action(
        row.token,
        1,
        view.get_group_scope(),
        view.get_group_display(),
    );
    until(|| {
        pump(&view, &app, &c);
        view.get_destination_picker_open() && view.get_picker_source_ready()
    });
    assert_eq!(view.get_section(), 5);
    let key = c.interaction.borrow().session().unwrap().key;
    interaction_backend_create(&c, key, DestinationKind::Playlist, "Exact A during Select All");
    until(|| {
        pump(&view, &app, &c);
        c.interaction_close_ready()
    });
    close(view, app, c);
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let catalog = db.playlist_catalog(None).unwrap();
    let row = catalog.rows.iter().find(|row| row.name.as_str() == "Exact A during Select All").unwrap();
    let page = db.membership_page(row.stamp, None).unwrap();
    assert_eq!(page.rows.iter().map(|row| row.track.get()).collect::<Vec<_>>(), vec![2, 1]);
    db.close().unwrap();
}

// Appended to the existing actual-root group fixture module by the owner.
fn interaction_backend_pump(view: &MainWindow, app: &Application, c: &Coordinator) {
    if let Some(snapshot) = app.snapshot() {
        c.advance_interaction(view, &snapshot);
    }
    pump(view, app, c);
}
fn interaction_backend_row(
    c: &Coordinator,
    view: &MainWindow,
    index: usize,
    action: interaction_actions::InteractionAction,
) -> interaction_actions::ExplicitIntent {
    use interaction_actions::*;
    let row = view.get_group_values().row_data(index).unwrap();
    let handle = c
        .fields
        .browser
        .borrow()
        .capture(
            &row.token,
            &view.get_group_scope(),
            &view.get_group_display(),
        )
        .unwrap();
    ExplicitIntent {
        id: c.interaction.borrow_mut().issue_intent().unwrap(),
        source: SourceSelector::GroupRow(handle),
        action,
        play_epoch: None,
        origin: Origin {
            visit: c.keyboard_navigation.get(),
            control: 1,
        },
    }
}
fn interaction_backend_wait_picker(
    view: &MainWindow,
    app: &Application,
    c: &Coordinator,
) -> interaction_actions::PickerKey {
    until(|| {
        interaction_backend_pump(view, app, c);
        c.interaction
            .borrow()
            .session()
            .is_some_and(|s| s.phase == interaction_actions::PickerPhase::Choosing)
    });
    c.interaction.borrow().session().unwrap().key
}
fn interaction_backend_create(
    c: &Coordinator,
    key: interaction_actions::PickerKey,
    kind: interaction_actions::DestinationKind,
    name: &str,
) {
    use interaction_actions::*;
    assert!(c.interaction.borrow_mut().edit_draft(key, kind, name));
    let request = c.interaction.borrow_mut().issue_submit(key).unwrap();
    assert!(matches!(
        c.submit_picker(PickerSubmit {
            key,
            request,
            kind,
            choice: DestinationChoice::Create(name.into())
        }),
        Admission::Accepted(_)
    ));
    assert_eq!(
        c.submit_picker(PickerSubmit {
            key,
            request,
            kind,
            choice: DestinationChoice::Create(name.into())
        }),
        Admission::Stale,
        "duplicate Create cannot start another driver"
    );
}
#[test]
fn interaction_backend_root_row_zero_unrelated_checks_create_once_and_frozen() {
    use interaction_actions::*;
    let (sandbox, db) = fixture(4, false);
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view, c) = open(&app);
    // Exact A row has tracks 2,1; zero checks must still admit it.
    assert_eq!(c.groups.borrow().checked(), 0);
    let row = interaction_backend_row(&c, &view, 0, InteractionAction::Destination);
    assert_eq!(c.request_interaction(row), Admission::Accepted(row.id));
    let key = interaction_backend_wait_picker(&view, &app, &c);
    let prepared = c.groups.borrow().prepared_capture().unwrap();
    let wrong = c.interaction.borrow().session().unwrap().intent;
    // A former/unissued intent cannot dismiss or hand off this frozen source.
    c.groups
        .borrow_mut()
        .dismiss_intent(group_checks::IntentId(wrong.0 + 1000));
    assert!(
        c.groups
            .borrow_mut()
            .handoff_capture(group_checks::IntentId(wrong.0 + 1000), prepared.token)
            .is_err()
    );
    assert!(
        c.groups
            .borrow()
            .owns_intent_capture(row.id, prepared.token)
    );
    // The modal freezes group updates while its source is retained.
    assert!(c.groups.borrow().proof().is_none());
    interaction_backend_create(&c, key, DestinationKind::Playlist, "Exact A once");
    until(|| {
        interaction_backend_pump(&view, &app, &c);
        c.action.borrow().is_none() && c.interaction_close_ready()
    });
    let outcome = c.interaction.borrow_mut().take_outcome().unwrap();
    assert_eq!(outcome.disposition, Disposition::Completed);
    until(|| {
        interaction_backend_pump(&view, &app, &c);
        c.groups.borrow().proof().is_some() && c.groups.borrow().capture_idle()
    });
    // B is checked, but another row A capture still remains A.
    check(&view, &app, &c, 1, true, 1);
    let row = interaction_backend_row(&c, &view, 0, InteractionAction::Destination);
    assert_eq!(c.request_interaction(row), Admission::Accepted(row.id));
    let key = interaction_backend_wait_picker(&view, &app, &c);
    interaction_backend_create(&c, key, DestinationKind::Queue, "Exact A queue");
    until(|| {
        interaction_backend_pump(&view, &app, &c);
        c.action.borrow().is_none() && c.interaction_close_ready()
    });
    c.begin_interaction_close();
    close(view, app, c);
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let playlists = db.playlist_catalog(None).unwrap();
    assert_eq!(playlists.rows.len(), 1);
    let playlist = playlists
        .rows
        .iter()
        .find(|r| r.name.as_str() == "Exact A once")
        .unwrap();
    let queue = db
        .queue_catalog()
        .unwrap()
        .into_iter()
        .find(|r| r.name.as_str() == "Exact A queue")
        .unwrap();
    for stamp in [playlist.stamp, queue.stamp] {
        assert_eq!(
            db.membership_page(stamp, None)
                .unwrap()
                .rows
                .iter()
                .map(|r| r.track.get())
                .collect::<Vec<_>>(),
            vec![2, 1]
        );
    }
    db.close().unwrap();
}
#[test]
fn interaction_backend_root_select_all_wait_stale_visit_cancel_and_close() {
    use interaction_actions::*;
    let (sandbox, db) = fixture(260, true);
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view, c) = open(&app);
    let row = interaction_backend_row(&c, &view, 0, InteractionAction::Destination);
    view.invoke_group_all(true, view.get_group_check_display());
    assert!(c.groups.borrow().selecting());
    assert_eq!(c.request_interaction(row), Admission::Accepted(row.id));
    assert_eq!(c.request_interaction(row), Admission::Busy);
    let key = interaction_backend_wait_picker(&view, &app, &c);
    assert_eq!(
        c.groups.borrow().checked(),
        260,
        "row request preserves original Select All"
    );
    c.dismiss_interaction(key, DismissReason::Escape);
    until(|| {
        interaction_backend_pump(&view, &app, &c);
        c.interaction_close_ready()
    });
    assert_eq!(c.groups.borrow().checked(), 260);
    until(|| {
        interaction_backend_pump(&view, &app, &c);
        c.groups.borrow().proof().is_some()
    });
    let stale = interaction_backend_row(&c, &view, 0, InteractionAction::Destination);
    c.retire_keyboard();
    assert_eq!(
        c.request_interaction(stale),
        Admission::Stale,
        "equal row/page data cannot resurrect a visit"
    );
    let row = interaction_backend_row(&c, &view, 0, InteractionAction::Destination);
    view.invoke_group_all(false, view.get_group_check_display());
    assert_eq!(c.request_interaction(row), Admission::Accepted(row.id));
    let key = c.interaction.borrow().session().unwrap().key;
    c.dismiss_interaction(key, DismissReason::Navigation);
    assert!(
        c.interaction_close_ready(),
        "unsubmitted waiting intent owns no SQL capture"
    );
    assert!(c.interaction.borrow_mut().take_focus().is_none());
    c.begin_interaction_close();
    close(view, app, c);
}
#[test]
fn interaction_backend_root_checked_union_cancel_before_driver_dispatch_and_close() {
    use interaction_actions::*;
    let (sandbox, db) = fixture(4, false);
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view, c) = open(&app);
    check(&view, &app, &c, 0, true, 1);
    check(&view, &app, &c, 1, true, 2);
    let id = c.interaction.borrow_mut().issue_intent().unwrap();
    let intent = ExplicitIntent {
        id,
        source: SourceSelector::CheckedGroups {
            display: c.groups.borrow().proof().unwrap(),
        },
        action: InteractionAction::Destination,
        play_epoch: None,
        origin: Origin {
            visit: c.keyboard_navigation.get(),
            control: 0,
        },
    };
    assert_eq!(c.request_interaction(intent), Admission::Accepted(id));
    let key = interaction_backend_wait_picker(&view, &app, &c);
    interaction_backend_create(&c, key, DestinationKind::Queue, "Cancelled checked union");
    let ticket = c.action.borrow().as_ref().unwrap().ticket();
    c.dismiss_interaction(key, DismissReason::Backdrop);
    assert_eq!(
        c.action.borrow().as_ref().unwrap().ticket(),
        ticket,
        "dismissal retains original Driver"
    );
    assert_eq!(c.request_interaction(intent), Admission::Busy);
    let started = Instant::now();
    let mut reported = false;
    until(|| {
        interaction_backend_pump(&view, &app, &c);
        if !reported && started.elapsed() > Duration::from_secs(2) {
            reported = true;
            eprintln!(
                "interaction cancel diagnostic: session={:?} message={} blocked={:?} driver={:?}",
                c.interaction.borrow().session(),
                c.interaction.borrow().message(),
                c.interaction_close_blocked(),
                c.action.borrow().as_ref().map(|a| (
                    a.done(),
                    a.blocked(),
                    a.action_effect(),
                    a.error.clone()
                ))
            );
        }
        c.action.borrow().is_none() && c.interaction_close_ready()
    });
    c.begin_interaction_close();
    close(view, app, c);
}

#[test]
fn interaction_backend_root_track_and_playlist_original_ready_existing_queue_and_create() {
    use interaction_actions::*;
    let (sandbox, db) = fixture(4, false);
    let playlist = db
        .create_playlist(CollectionName::new("Original source Playlist").unwrap())
        .unwrap();
    let playlist = db
        .append_member(playlist, TrackId::new(1).unwrap())
        .unwrap();
    db.append_member(playlist, TrackId::new(3).unwrap()).unwrap();
    let queue = db
        .create_user_queue(CollectionName::new("Existing target Queue").unwrap())
        .unwrap();
    let queue = db.append_member(queue, TrackId::new(4).unwrap()).unwrap();
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view, c) = open(&app);
    view.invoke_navigate(0);
    until(|| {
        interaction_backend_pump(&view, &app, &c);
        c.table.actions.borrow().scope().is_some()
            && c.table.selection_ready()
            && c.groups.borrow().capture_idle()
            && c.table.visible.borrow().iter().any(|r| r.track.get() == 1 && r.checked.is_some())
    });
    let row = *c.table.visible.borrow().iter().find(|row| row.track.get() == 1).unwrap();
    let press = view.invoke_table_press_validate(crate::ui::SongPress {
        valid: true,
        identity: "t:1".into(),
        scope: view.get_table_scope(),
        display: view.get_table_display(),
        index: row.index as i32,
        checked: row.checked.unwrap(),
        action: 1,
        ..Default::default()
    });
    assert!(press.valid);
    view.invoke_table_intent(press, 0., 0.);
    let key = interaction_backend_wait_picker(&view, &app, &c);
    let menu = c.table.actions.borrow().menu().unwrap();
    assert_eq!(menu.kind, s::CaptureKind::SingleRow(row.track));
    let id = c.interaction.borrow().session().unwrap().intent;
    let request = c.interaction.borrow_mut().issue_submit(key).unwrap();
    let stamp = latest_snapshot(&app)
        .queues
        .rows
        .iter()
        .find(|r| r.stamp.id == queue.id)
        .unwrap()
        .stamp;
    assert_eq!(
        c.submit_picker(PickerSubmit {
            key,
            request,
            kind: DestinationKind::Playlist,
            choice: DestinationChoice::Existing(stamp)
        }),
        Admission::Stale
    );
    assert_eq!(
        c.submit_picker(PickerSubmit {
            key,
            request,
            kind: DestinationKind::Queue,
            choice: DestinationChoice::Existing(stamp)
        }),
        Admission::Accepted(id)
    );
    until(|| {
        interaction_backend_pump(&view, &app, &c);
        c.action.borrow().is_none() && c.interaction_close_ready()
    });
    view.invoke_navigate(1);
    until(|| {
        interaction_backend_pump(&view, &app, &c);
        view.get_playlist_selection_ready() && view.get_playlist_rows().row_data(0)
            .is_some_and(|row| row.ready && row.name == "Original source Playlist")
    });
    view.invoke_playlist_action(
        PlaylistAction::AddQueue,
        view.get_playlist_rows().row_data(0).unwrap().token,
        view.get_playlist_revision(),
        false,
    );
    let key = interaction_backend_wait_picker(&view, &app, &c);
    assert!(c.staging.borrow().as_ref().is_some_and(|s| s.ready && s.capture.is_some()));
    interaction_backend_create(&c, key, DestinationKind::Queue, "Queue from exact Playlist");
    until(|| {
        interaction_backend_pump(&view, &app, &c);
        c.action.borrow().is_none() && c.interaction_close_ready()
    });
    c.begin_interaction_close();
    close(view, app, c);
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let existing = db.collection_summary(queue.id).unwrap();
    let created = db
        .queue_catalog()
        .unwrap()
        .into_iter()
        .find(|r| r.name.as_str() == "Queue from exact Playlist")
        .unwrap();
    for (stamp, expected) in [(existing.stamp, vec![4, 1]), (created.stamp, vec![1, 3])] {
        assert_eq!(
            db.membership_page(stamp, None)
                .unwrap()
                .rows
                .iter()
                .map(|r| r.track.get())
                .collect::<Vec<_>>(),
            expected
        );
    }
    db.close().unwrap();
}

// A1/A2 focused generated-root ownership discriminators; no native output.
fn interaction_refusal_initial_ready(view: &MainWindow, app: &Application, c: &Coordinator) {
    until(|| {
        interaction_backend_pump(view, app, c);
        c.pending.borrow().is_empty()
            && c.deletion.borrow().close_ready()
            && c.groups.borrow().proof().is_some()
    });
}
fn interaction_refusal_next_admit(
    view: &MainWindow,
    app: &Application,
    c: &Coordinator,
) -> (QueueTicket, u64, w::Request) {
    let ticket = c.action.borrow().as_ref().unwrap().ticket();
    until(|| app.queue_preparation_ready(ticket));
    loop {
        let (local, request) = c.action.borrow_mut().as_mut().unwrap().next(app).unwrap();
        if !matches!(request, w::Request::Reclaim) {
            return (ticket, local, request);
        }
        assert!(c.enqueue(Client::Actions, Route::Action(local), request));
        until(|| {
            c.dispatch();
            if let Some(completion) = app.take_collection_completion() {
                c.completion(view, completion);
            }
            c.free(Client::Actions)
        });
    }
}
fn interaction_refusal_known_nonadmission(facade: bool) {
    use interaction_actions::*;
    let (sandbox, db) = fixture(4, false);
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view, c) = open(&app);
    interaction_refusal_initial_ready(&view, &app, &c);
    let intent = interaction_backend_row(&c, &view, 0, InteractionAction::Destination);
    assert_eq!(
        c.request_interaction(intent),
        Admission::Accepted(intent.id)
    );
    let key = interaction_backend_wait_picker(&view, &app, &c);
    until(|| {
        interaction_backend_pump(&view, &app, &c);
        c.pending.borrow().is_empty()
    });
    c.stop_continuation();
    interaction_backend_create(&c, key, DestinationKind::Queue, "Known nonadmitted action");
    let (ticket, local, request) = interaction_refusal_next_admit(&view, &app, &c);
    assert!(matches!(
        &request,
        w::Request::Action(w::actions::Request::AdmitGroups { .. })
    ));
    assert!(c.interaction_driver_request_started(ticket, local, &request));
    let count_route = Route::Count(c.library_revision.get(), c.catalog.borrow().incarnation());
    assert!(c.enqueue(Client::Actions, count_route, w::Request::PlaylistCount));
    if facade {
        c.dispatch();
        // The first original client request remains owned by its original
        // pending/Reply lane until the root consumes its count completion.
        let (reason, returned) = app
            .try_collection_request(Client::Actions, 1_000_000 + local, request)
            .expect_err("original client must be Busy");
        assert!(matches!(
            reason,
            kouphonic::application::CommandAdmission::Busy
                | kouphonic::application::CommandAdmission::Full
        ));
        assert!(matches!(
            *returned,
            w::Request::Action(w::actions::Request::AdmitGroups { .. })
        ));
    } else {
        assert!(!c.enqueue(Client::Actions, Route::Action(local), request));
    }
    // The actual original nonadmission route clears the Driver's pending
    // serial and only the same ticket/local evidence. No mutation ran.
    c.not_admitted(Route::Action(local));
    c.begin_interaction_close();
    view.set_closing(true);
    c.begin_close(&view);
    until(|| {
        interaction_backend_pump(&view, &app, &c);
        c.close_ready() && c.interaction_close_ready()
    });
    let outcome = c.interaction.borrow_mut().take_outcome().unwrap();
    assert_eq!(outcome.disposition, Disposition::Rejected);
    assert!(c.interaction_close_blocked().is_none());
    close(view, app, c);
    let db = Database::open(sandbox.paths.clone()).unwrap();
    assert!(
        !db.queue_catalog()
            .unwrap()
            .iter()
            .any(|r| r.name.as_str() == "Known nonadmitted action")
    );
    db.close().unwrap();
}

#[test]
fn interaction_refusal_root_known_enqueue_nonadmission_cancel_close() {
    interaction_refusal_known_nonadmission(false);
}
#[test]
fn interaction_refusal_root_known_facade_nonadmission_cancel_close() {
    interaction_refusal_known_nonadmission(true);
}

fn interaction_refusal_grant_busy(action: interaction_actions::InteractionAction) {
    use interaction_actions::*;
    let (sandbox, db) = fixture(4, false);
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view, c) = open(&app);
    interaction_refusal_initial_ready(&view, &app, &c);
    let blocker = app
        .begin_queue_preparation(PreparedDestination::CreateQueue)
        .unwrap();
    let blocker_ticket = blocker.ticket();
    let intent = interaction_backend_row(&c, &view, 0, action);
    assert_eq!(
        c.request_interaction(intent),
        Admission::Accepted(intent.id)
    );
    if action == InteractionAction::Destination {
        let key = interaction_backend_wait_picker(&view, &app, &c);
        assert!(c.interaction.borrow_mut().edit_draft(
            key,
            DestinationKind::Queue,
            "Explicit destination refusal"
        ));
        let request = c.interaction.borrow_mut().issue_submit(key).unwrap();
        assert_eq!(
            c.submit_picker(PickerSubmit {
                key,
                request,
                kind: DestinationKind::Queue,
                choice: DestinationChoice::Create("Explicit destination refusal".into())
            }),
            Admission::Unavailable
        );
        assert_eq!(
            c.interaction.borrow().session().unwrap().phase,
            PickerPhase::Choosing
        );
        assert!(
            c.source.borrow().is_some(),
            "explicit destination refusal retains its frozen source"
        );
        c.dismiss_interaction(key, DismissReason::Escape);
    } else {
        until(|| {
            interaction_backend_pump(&view, &app, &c);
            c.interaction
                .borrow()
                .session()
                .is_some_and(|s| s.phase == PickerPhase::Retiring)
                || c.interaction_close_ready()
        });
        let outcome = c.interaction.borrow_mut().take_outcome().unwrap();
        assert_eq!(outcome.disposition, Disposition::Rejected);
        assert!(outcome.message.contains("not admitted"));
        assert!(
            c.error_message()
                .is_some_and(|message| message.contains("not admitted")),
            "automatic refusal uses the existing visible notification owner"
        );
        assert!(
            c.action.borrow().is_none(),
            "grant refusal cannot construct a Driver or issue Play"
        );
        assert!(c.source.borrow().is_none());
        assert!(
            c.interaction
                .borrow_mut()
                .issue_submit(outcome.key)
                .is_none()
        );
        assert_eq!(
            c.submit_picker(PickerSubmit {
                key: outcome.key,
                request: outcome.request,
                kind: DestinationKind::Queue,
                choice: DestinationChoice::Create("Must not retarget Play".into())
            }),
            Admission::Stale
        );
    }
    until(|| {
        interaction_backend_pump(&view, &app, &c);
        c.interaction_close_ready() && c.groups.borrow().capture_idle()
    });
    assert!(latest_snapshot(&app).playing.is_none());
    assert_eq!(
        app.finish_retired_queue_preparation(blocker).unwrap(),
        blocker_ticket
    );
    c.begin_interaction_close();
    close(view, app, c);
    let db = Database::open(sandbox.paths.clone()).unwrap();
    assert!(
        db.queue_catalog().unwrap().iter().all(|r| r.temporary),
        "no hidden retry or user Queue creation ran"
    );
    db.close().unwrap();
}

#[test]
fn interaction_refusal_root_automatic_play_grant_busy_retires_source() {
    interaction_refusal_grant_busy(interaction_actions::InteractionAction::Play);
}
#[test]
fn interaction_refusal_root_automatic_shuffle_grant_busy_retires_source() {
    interaction_refusal_grant_busy(interaction_actions::InteractionAction::Shuffle);
}
#[test]
fn interaction_refusal_root_destination_grant_busy_retains_choosing_until_dismissal() {
    interaction_refusal_grant_busy(interaction_actions::InteractionAction::Destination);
}

#[test]
fn interaction_refusal_root_accepted_held_reply_stays_owned_until_actual_retire() {
    use interaction_actions::*;
    let (sandbox, db) = fixture(4, false);
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view, c) = open(&app);
    interaction_refusal_initial_ready(&view, &app, &c);
    let intent = interaction_backend_row(&c, &view, 0, InteractionAction::Destination);
    assert_eq!(
        c.request_interaction(intent),
        Admission::Accepted(intent.id)
    );
    let key = interaction_backend_wait_picker(&view, &app, &c);
    until(|| {
        interaction_backend_pump(&view, &app, &c);
        c.pending.borrow().is_empty()
    });
    c.stop_continuation();
    interaction_backend_create(&c, key, DestinationKind::Queue, "Held original admission");
    let (ticket, local, request) = interaction_refusal_next_admit(&view, &app, &c);
    assert!(c.interaction_driver_request_started(ticket, local, &request));
    assert!(c.enqueue(Client::Actions, Route::Action(local), request));
    // Hold one actual original completion without dispatching its payload. No
    // other consumer runs while the fixture owns this receipt.
    let mut held = None;
    until(|| {
        // Busy/Full retains the same unsent request for the next dispatch.
        c.dispatch();
        held = app.take_collection_completion();
        held.is_some()
    });
    let held = held.unwrap();
    assert_eq!(held.client, Client::Actions);
    assert!(held.admission.is_none());
    assert!(matches!(
        &held.result,
        Ok(Payload::Action(w::actions::Response::Admitted(_)))
    ));
    assert!(!c.interaction_driver_not_admitted(ticket, local + 1));
    c.begin_interaction_close();
    c.advance_interaction(&view, &latest_snapshot(&app));
    assert_eq!(c.action.borrow().as_ref().unwrap().ticket(), ticket);
    assert!(!c.interaction_close_ready());
    assert!(
        !c.interaction_readback_resolved(
            ticket,
            kouphonic::collections::SnapshotOutcome::Retired(None)
        ),
        "an early scalar cannot release a pending original Driver"
    );
    c.completion(&view, held);
    view.set_closing(true);
    c.begin_close(&view);
    until(|| {
        interaction_backend_pump(&view, &app, &c);
        c.close_ready() && c.interaction_close_ready()
    });
    assert_eq!(
        c.interaction
            .borrow_mut()
            .take_outcome()
            .unwrap()
            .disposition,
        Disposition::Rejected
    );
    close(view, app, c);
    let db = Database::open(sandbox.paths.clone()).unwrap();
    assert!(
        !db.queue_catalog()
            .unwrap()
            .iter()
            .any(|r| r.name.as_str() == "Held original admission")
    );
    db.close().unwrap();
}
