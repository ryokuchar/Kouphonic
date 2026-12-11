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
    let sandbox = crate::test_support::Sandbox::new("interaction-adapter-current-snapshots");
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
#[track_caller]
fn admit<T>(mut submit: impl FnMut() -> Result<T, crate::application::CommandAdmission>) -> T {
    use crate::application::CommandAdmission;
    let mut accepted = None;
    until(|| match submit() {
        Ok(ticket) => {
            accepted = Some(ticket);
            true
        }
        Err(CommandAdmission::Busy | CommandAdmission::Full) => false,
        Err(error) => panic!("Fixture command refused: {error:?}"),
    });
    accepted.unwrap()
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
        !view.get_group_loading() && c.groups.borrow().proof().is_some()
            && view.get_group_values().row_data(1).is_some_and(|row| !row.token.is_empty())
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
    let mut selected = None;
    until(|| {
        if let Some(snapshot) = app.snapshot() {
            selected = snapshot.selected;
            true
        } else {
            false
        }
    });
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
fn create_queue_in_picker(view:&MainWindow,app:&Application,c:&Coordinator,name:&str){
    until(|| {pump(view,app,c);view.get_destination_picker_open() && view.get_picker_source_ready()});
    let session=view.get_picker_session();
    view.invoke_picker_draft_edited(session.clone(),crate::ui::DestinationKind::Queue,name.into());
    let request=view.invoke_picker_issue_request(session.clone());
    assert!(!request.is_empty());
    view.invoke_picker_create(session,crate::ui::DestinationKind::Queue,name.into(),request);
    until(|| {pump(view,app,c);c.action.borrow().is_none() && c.interaction_close_ready()});
}

#[test]
fn collection_actions_editing_picker_publication_preserves_unicode_drafts_and_selection() {
    let (sandbox, db) = fixture(4, false);
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view, c) = open(&app);
    until(|| { pump(&view, &app, &c); view.get_group_values().row_count() >= 2 });
    check(&view, &app, &c, 1, true, 1);
    let original_check_display = view.get_group_check_display();
    let row = view.get_group_values().row_data(0).unwrap();
    view.invoke_group_action(row.token, 1, view.get_group_scope(), view.get_group_display());
    until(|| { pump(&view, &app, &c); view.get_destination_picker_open() && view.get_picker_source_ready() });
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let session = view.get_picker_session();
        view.invoke_picker_draft_edited(session.clone(), crate::ui::DestinationKind::Playlist, "音楽🎵".into());
        view.invoke_picker_draft_edited(session.clone(), crate::ui::DestinationKind::Queue, " Queue 🎻 ".into());
        assert_eq!(view.get_picker_normalized_playlist(), "音楽🎵");
        assert_eq!(view.get_picker_normalized_queue(), "Queue 🎻");
        assert!(view.get_picker_can_create_playlist() && view.get_picker_can_create_queue());
        let key = c.interaction.borrow().resolve_key(&session).unwrap();
        let (_, calls, bytes) = crate::performance_support::allocations(|| {
            for _ in 0..16 { c.publish_interaction_ui(&view); }
        });
        println!("collection_actions_editing picker_publication repeats=16 rust_calls={calls} rust_requested_bytes={bytes}");
        assert_eq!(view.get_picker_playlist_draft(), "音楽🎵");
        assert_eq!(view.get_picker_validated_playlist(), "音楽🎵");
        assert_eq!(view.get_picker_queue_draft(), " Queue 🎻 ");
        assert_eq!(c.groups.borrow().checked(), 1);
        // The open picker has no playlist destinations; its first stop is the
        // actual playlist editor. Move its caret, republish, then insert there.
        let _ = view.window().take_snapshot().unwrap();
        let send = |text: slint::SharedString| {
            use slint::platform::WindowEvent;
            view.window().dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
            view.window().dispatch_event(WindowEvent::KeyReleased { text });
        };
        send(slint::platform::Key::Home.into());
        send(slint::platform::Key::RightArrow.into());
        for _ in 0..4 { c.publish_interaction_ui(&view); }
        send("Z".into());
        assert_eq!(view.get_picker_playlist_draft(), "音Z楽🎵");
        for (exact, normalized, valid) in [
            (" \u{3000}".to_owned(), "".to_owned(), false),
            ("x".repeat(129), "".to_owned(), false),
            ("😀".repeat(128), "😀".repeat(128), true),
        ] {
            view.invoke_picker_draft_edited(session.clone(), crate::ui::DestinationKind::Queue, exact.clone().into());
            assert_eq!(view.get_picker_queue_draft().as_str(), exact);
            assert_eq!(view.get_picker_normalized_queue().as_str(), normalized);
            assert_eq!(view.get_picker_can_create_queue(), valid);
        }
        // A stale session and oversize input cannot replace this owner's draft.
        view.invoke_picker_draft_edited("retired-picker".into(), crate::ui::DestinationKind::Queue, "Wrong".into());
        view.invoke_picker_draft_edited(session.clone(), crate::ui::DestinationKind::Queue, "x".repeat(513).into());
        assert_eq!(c.interaction.borrow().draft(key, interaction_actions::DestinationKind::Queue), Some("😀".repeat(128).as_str()));
        view.invoke_picker_dismissed(session);
        until(|| { pump(&view, &app, &c); c.interaction_close_ready() });
        assert_eq!(c.groups.borrow().checked(), 1);
        until(|| {
            pump(&view, &app, &c);
            c.groups.borrow().proof().is_some() && c.groups.borrow().capture_idle()
        });
        assert_ne!(view.get_group_check_display(), original_check_display);
        let checked = view.get_group_values().row_data(1).unwrap();
        view.invoke_group_checked(checked.token.clone(), false, original_check_display.clone());
        pump(&view, &app, &c);
        assert_eq!(c.groups.borrow().checked(), 1, "Retired check authority cannot return after cleanup");
        check(&view, &app, &c, 1, false, 0);
        check(&view, &app, &c, 1, true, 1);
    }));
    close(view, app, c);
    if let Err(error) = result { std::panic::resume_unwind(error); }
    let db = Database::open(sandbox.paths.clone()).unwrap();
    assert!(db.playlist_catalog(None).unwrap().rows.is_empty());
    db.close().unwrap();
}

#[test]
fn interaction_adapter_playlist_row_checked_and_track_checked_keep_distinct_original_sources(){
    let (sandbox,db)=fixture(4,false);
    for (name,tracks) in [("A row Playlist",[1,2]),("B checked Playlist",[3,4])] {
        let mut stamp=db.create_playlist(CollectionName::new(name).unwrap()).unwrap();
        for track in tracks {stamp=db.append_member(stamp,TrackId::new(track).unwrap()).unwrap();}
    }
    db.close().unwrap();
    let app=Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view,c)=open(&app);
    view.invoke_navigate(1);
    until(|| {pump(&view,&app,&c);view.get_playlist_selection_ready() && view.get_playlist_rows().row_count()==2});
    let rows=view.get_playlist_rows();
    let row=rows.row_data(0).unwrap();
    let other=rows.row_data(1).unwrap();
    view.invoke_playlist_checked(other.token.clone(),true,view.get_playlist_revision());
    until(|| {pump(&view,&app,&c);c.selection.borrow().checked_count()==1 && view.get_playlist_selection_ready()});
    view.invoke_playlist_action(PlaylistAction::AddPlaylist,row.token,view.get_playlist_revision(),false);
    create_queue_in_picker(&view,&app,&c,"Only row Playlist source");
    drop(rows);
    until(|| {pump(&view,&app,&c);view.get_playlist_selection_ready()});
    // Refresh the genuine checked intent if the shared catalog currency changed.
    if c.selection.borrow().checked_count()==0 {
        let rows=view.get_playlist_rows();
        let row=(0..rows.row_count()).filter_map(|i|rows.row_data(i)).find(|r|r.name==other.name).unwrap();
        view.invoke_playlist_checked(row.token,true,view.get_playlist_revision());
    }
    until(|| {pump(&view,&app,&c);c.selection.borrow().checked_count()==1 && view.get_playlist_selection_ready()});
    view.invoke_playlist_action(PlaylistAction::AddPlaylist,"".into(),view.get_playlist_revision(),true);
    create_queue_in_picker(&view,&app,&c,"Only checked Playlist source");
    view.invoke_navigate(0);
    until(|| {pump(&view,&app,&c);c.table.selection_ready() && c.table.summary_current.get()
        && view.get_field_actions_current() && c.table.visible.borrow().len()==4});
    for track in [2,4] {
        let row=c.table.visible.borrow().iter().find(|r|r.track==TrackId::new(track).unwrap()).copied().unwrap();
        let press=crate::ui::SongPress {valid:true,identity:format!("t:{track}").into(),scope:view.get_table_scope(),display:view.get_table_display(),capture:"".into(),index:row.index as i32,checked:row.checked.unwrap(),shift:false,action:0};
        let accepted=view.invoke_table_press_validate(press);
        assert!(accepted.valid);
        view.invoke_table_intent(accepted,0.,0.);
        until(|| {pump(&view,&app,&c);c.table.selection_ready() && c.table.summary_current.get()
            && c.table.visible.borrow().iter().any(|r|r.track==TrackId::new(track).unwrap() && r.checked==Some(true))});
    }
    let press=crate::ui::SongPress {valid:true,identity:"".into(),scope:view.get_table_scope(),display:view.get_table_display(),capture:"".into(),index:-1,checked:false,shift:false,action:4};
    let accepted=view.invoke_table_press_validate(press);
    assert!(accepted.valid);
    view.invoke_table_intent(accepted,0.,0.);
    create_queue_in_picker(&view,&app,&c,"Only checked track source");
    close(view,app,c);
    let db=Database::open(sandbox.paths.clone()).unwrap();
    for (name,expected) in [("Only row Playlist source",vec![1,2]),("Only checked Playlist source",vec![3,4]),("Only checked track source",vec![2,4])] {
        let stamp=db.queue_catalog().unwrap().iter().find(|r|r.name.as_str()==name).unwrap().stamp;
        let actual=db.membership_page(stamp,None).unwrap().rows.iter().map(|r|r.track.get()).collect::<Vec<_>>();
        assert_eq!(actual,expected,"{name}");
    }
    db.close().unwrap();
}

// Callback-level integrated proof: generated UI ports, real SQL capture/Driver,
// shared picker Create columns and original close. No desktop or audio endpoint.
#[test]
fn interaction_adapter_group_row_both_create_columns_ignore_checked_other_group() {
    group_create_columns_with_scheduling(false);
}

#[test]
fn interaction_adapter_duplicate_create_held_original_command_retains_one_driver_and_close() {
    group_create_columns_with_scheduling(true);
}

fn group_create_columns_with_scheduling(hold_original: bool) {
    let (sandbox, db) = fixture(4, false);
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view, c) = open(&app);
    check(&view, &app, &c, 1, true, 1);
    for (column, name) in [
        (crate::ui::DestinationKind::Playlist, "UI exact A Playlist"),
        (crate::ui::DestinationKind::Queue, "UI exact A Queue"),
    ] {
        until(|| {
            pump(&view, &app, &c);
            c.groups.borrow().proof().is_some() && c.groups.borrow().capture_idle()
        });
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
        assert_eq!(c.groups.borrow().checked(), 1);
        assert!(view.get_song_menu_capture().is_empty());
        let session = view.get_picker_session();
        view.invoke_picker_draft_edited(session.clone(), column, name.into());
        let trace_session = session.clone();
        let gate = app.test_prepared_command_gate();
        let hold = hold_original.then(||gate.arm());
        let request = view.invoke_picker_issue_request(session.clone());
        assert!(!request.is_empty());
        view.invoke_picker_create(session.clone(), column, name.into(), request.clone());
        // Temporary mailbox contention retains this exact request for the UI
        // owner to service. A second submit could replace the case under test.
        let mut ticket = None;
        until(|| {
            ticket = c.action.borrow().as_ref().map(Driver::ticket);
            if ticket.is_some() {
                return true;
            }
            assert!(
                c.interaction.borrow().has_pending_submit(),
                "Create lost original request {request}: {}",
                view.get_error_message(),
            );
            pump(&view, &app, &c);
            false
        });
        let ticket = ticket.unwrap();
        let trace_request = request.clone();
        if hold_original {
            until(|| {pump(&view,&app,&c);gate.reached.load(std::sync::atomic::Ordering::Acquire)});
            assert_eq!(c.action.borrow().as_ref().unwrap().service_readiness(&app),ServiceReadiness::AwaitAcknowledgment);
            assert!(!c.interaction_close_ready());
            assert_eq!(app.queue_preparation_cleanup_status(), Ok(false));
        }
        let admitted = app.test_latest_command_id();
        // The same submit cannot create a second Driver/resource.
        view.invoke_picker_create(session, column, name.into(), request);
        assert_eq!(app.test_latest_command_id(), admitted);
        assert_eq!(c.action.borrow().as_ref().unwrap().ticket(),ticket);
        println!("CREATE_SINGLE_ADMISSION held={hold_original} name={name} session={trace_session} request={trace_request} ticket={ticket:?}");
        drop(hold);
        let started = Instant::now();
        let mut diagnosed = false;
        until(|| {
            pump(&view, &app, &c);
            if !diagnosed && started.elapsed() > Duration::from_secs(1) {
                diagnosed = true;
                eprintln!("CREATE_DIAGNOSTIC name={name} session={trace_session} request={trace_request} state={} driver={:?} blocked={:?} receipt_pending={} group_capture_idle={} group_owned={} requests={} app_cleanup={:?} queues={:?} error={}",
                    c.interaction.borrow().diagnostic_state(),
                    c.action.borrow().as_ref().map(|d|d.diagnostic_state()),c.interaction_close_blocked(),
                    c.interaction_receipt_pending(),c.groups.borrow().capture_idle(),c.groups.borrow().capture_owned(),
                    c.pending.borrow().len(),app.queue_preparation_cleanup_status(),app.snapshot().map(|s|s.queues),view.get_error_message());
            }
            c.action.borrow().is_none() && c.interaction_close_ready()
        });
        println!("CREATE_COMPLETED name={name} session={trace_session} request={trace_request} driver_retired=true interaction_close_ready=true");
        assert!(!view.get_destination_picker_open());
    }
    close(view, app, c);
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let playlists = db.playlist_catalog(None).unwrap();
    assert_eq!(playlists.rows.len(), 1);
    let p = playlists
        .rows
        .iter()
        .find(|r| r.name.as_str() == "UI exact A Playlist")
        .unwrap()
        .stamp;
    let q = db
        .queue_catalog()
        .unwrap()
        .iter()
        .find(|r| r.name.as_str() == "UI exact A Queue")
        .unwrap()
        .stamp;
    for stamp in [p, q] {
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
fn interaction_adapter_generated_title_right_click_captures_only_that_track() {
    use slint::platform::{PointerEventButton, WindowEvent};
    let (sandbox, db) = fixture(4, false);
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view, c) = open(&app);
    view.invoke_navigate(0);
    view.show().unwrap();
    until(|| {
        pump(&view, &app, &c);
        view.window().take_snapshot().unwrap();
        c.fields.rows.row_count() == 4
            && c.table.selection_ready()
            && c.table.summary_current.get()
            && c.table
                .visible
                .borrow()
                .iter()
                .any(|r| r.index == 1 && r.checked.is_some())
    });
    let track = c
        .table
        .visible
        .borrow()
        .iter()
        .find(|r| r.index == 1)
        .unwrap()
        .track;
    let height = view.get_song_row_height();
    let point = slint::LogicalPosition::new(
        view.get_song_viewport_x() + 2. * height + 20.,
        view.get_song_viewport_y() + view.get_song_scroll_y() + 1.5 * height,
    );
    view.window().dispatch_event(WindowEvent::PointerPressed {
        position: point,
        button: PointerEventButton::Right,
    });
    view.window().dispatch_event(WindowEvent::PointerReleased {
        position: point,
        button: PointerEventButton::Right,
    });
    until(|| {
        pump(&view, &app, &c);
        view.window().take_snapshot().unwrap();
        view.get_destination_picker_open() && view.get_picker_source_ready()
    });
    assert!(view.get_song_menu_capture().is_empty());
    assert_eq!(
        c.table.actions.borrow().menu().unwrap().kind,
        s::CaptureKind::SingleRow(track)
    );
    let session = view.get_picker_session();
    view.invoke_picker_draft_edited(
        session.clone(),
        crate::ui::DestinationKind::Playlist,
        "UI exact track".into(),
    );
    let request = view.invoke_picker_issue_request(session.clone());
    view.invoke_picker_create(
        session,
        crate::ui::DestinationKind::Playlist,
        "UI exact track".into(),
        request,
    );
    until(|| {
        pump(&view, &app, &c);
        c.action.borrow().is_none() && c.interaction_close_ready()
    });
    close(view, app, c);
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let p = db.playlist_catalog(None).unwrap().rows[0].stamp;
    assert_eq!(
        db.membership_page(p, None)
            .unwrap()
            .rows
            .iter()
            .map(|r| r.track)
            .collect::<Vec<_>>(),
        vec![track]
    );
    db.close().unwrap();
}

#[test]
fn interaction_adapter_generated_title_double_left_uses_automatic_play_without_menu() {
    use slint::platform::{PointerEventButton, WindowEvent};
    let (sandbox, db) = fixture(4, false);
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view, c) = open(&app);
    view.invoke_navigate(0);
    view.show().unwrap();
    until(|| {
        pump(&view, &app, &c);
        view.window().take_snapshot().unwrap();
        c.fields.rows.row_count() == 4 && c.table.selection_ready()
            && c.table.summary_current.get()
            && c.table.visible.borrow().iter().any(|r| r.index == 1 && r.checked.is_some())
    });
    // Hold the genuine original preparation grant so this gesture exercises
    // automatic Play admission/refusal without opening any audio endpoint.
    let blocker = app.begin_queue_preparation(PreparedDestination::CreateQueue).unwrap();
    let ticket = blocker.ticket();
    let h = view.get_song_row_height();
    let position = slint::LogicalPosition::new(
        view.get_song_viewport_x() + 2. * h + 20.,
        view.get_song_viewport_y() + view.get_song_scroll_y() + 1.5 * h,
    );
    for click in 0..2 {
        view.window().dispatch_event(WindowEvent::PointerPressed { position, button: PointerEventButton::Left });
        view.window().dispatch_event(WindowEvent::PointerReleased { position, button: PointerEventButton::Left });
        if click == 0 {
            assert!(!view.get_destination_picker_open());
            assert!(view.get_song_menu_capture().is_empty());
            assert!(c.interaction_close_ready());
        }
    }
    until(|| {
        pump(&view, &app, &c);
        c.interaction_close_ready() && c.table.actions.borrow().capture_drained()
            && c.error_message().is_some_and(|m| m.contains("not admitted"))
    });
    assert!(!view.get_destination_picker_open());
    assert!(view.get_song_menu_capture().is_empty());
    assert!(c.action.borrow().is_none());
    assert!(latest_snapshot(&app).playing.is_none());
    assert_eq!(app.finish_retired_queue_preparation(blocker).unwrap(), ticket);
    until(|| app.snapshot().is_some_and(|s| s.queues.acknowledgment.is_some_and(|a| a.ticket == ticket)));
    close(view, app, c);
}

#[test]
fn interaction_adapter_rapid_title_and_artwork_plays_keep_only_latest_waiting_row() {
    use crate::application::Command;
    use crate::playback::device::{DevicePlayback, DeviceState};
    use slint::platform::{PointerEventButton, WindowEvent};

    let sandbox = crate::test_support::Sandbox::new("rapid-track-row-play");
    let music = crate::import::tests::music(&sandbox);
    for index in 0..3 {
        crate::import::tests::recovery_long_wave(&music.join(format!("row-{index}.wav")));
    }
    let trace = Arc::new(retirement_output::Trace::default());
    let app = Rc::new(
        Application::spawn_with_factory(sandbox.paths.clone(), move |engine, request| {
            let trace = trace.clone();
            DevicePlayback::with_output_factory(engine, request.endpoint, Box::new(move |_, generation| {
                Ok((crate::platform::output_events::Factory::wrap(
                    retirement_output::Factory { trace: trace.clone(), generation },
                ), retirement_output::signals()))
            }))
        })
        .unwrap(),
    );
    until(|| app.snapshot().is_some_and(|s| s.state == ApplicationState::Ready && s.fields.ready()));
    admit(|| app.try_command(Command::Import(music.clone())));
    until(|| app.snapshot().is_some_and(|s| s.import.finished() && s.import.retired && s.count == 3));
    let view = crate::ui::tests::isolated_component();
    view.window().set_size(slint::PhysicalSize::new(1100, 800));
    view.set_ready(true);
    let c = Coordinator::attach(&view, app.clone(), Rc::new(ContinuousModel::new()));
    view.show().unwrap();
    until(|| {
        pump(&view, &app, &c);
        view.window().take_snapshot().unwrap();
        !view.get_track_table_busy()
            && c.table.selection_ready()
            && c.table.visible.borrow().iter().filter(|r| r.checked.is_some()).count() == 3
    });
    let last = c.table.visible.borrow().iter().find(|r| r.index == 2).unwrap().track;
    let click = |row: i32, x: f32, times: usize| {
        let height = view.get_song_row_height();
        let position = slint::LogicalPosition::new(
            view.get_song_viewport_x() + x * height,
            view.get_song_viewport_y() + view.get_song_scroll_y() + (row as f32 + 0.5) * height,
        );
        for _ in 0..times {
            view.window().dispatch_event(WindowEvent::PointerPressed { position, button: PointerEventButton::Left });
            view.window().dispatch_event(WindowEvent::PointerReleased { position, button: PointerEventButton::Left });
        }
    };
    click(0, 2.5, 2);
    until(|| {
        pump(&view, &app, &c);
        c.action.borrow().is_some()
    });
    let original = c.action.borrow().as_ref().unwrap().ticket();
    assert!(view.get_collection_busy());
    assert!(!view.get_track_table_busy());
    click(1, 1.5, 2);
    click(2, 2.5, 2);
    click(1, 0.5, 1);
    assert_eq!(c.action.borrow().as_ref().unwrap().ticket(), original);
    assert_eq!(app.transport_intent_epoch(), original.0);
    until(|| {
        pump(&view, &app, &c);
        c.interaction_close_ready()
            && c.action.borrow().is_none()
            && c.table.visible.borrow().iter().any(|r| r.index == 1 && r.checked == Some(true))
            && app.snapshot().is_some_and(|s| {
                s.queues.current.is_some_and(|m| m.track == last)
                    && s.queues.rows.iter().any(|r| r.temporary && r.count == Some(1))
                    && s.playback.as_ref().is_some_and(|p| p.state == DeviceState::Playing)
            })
    });
    assert_eq!(app.transport_intent_epoch(), original.0 + 1);

    until(|| {
        pump(&view, &app, &c);
        !c.row_play_in_progress() && c.table.selection_ready()
    });
    view.invoke_request_table_keyboard(0, 3);
    assert!(c.action.borrow().as_ref().is_some_and(Driver::is_keyboard_row_play));
    assert!(!view.get_track_table_busy());
    let artwork_track = c.table.visible.borrow().iter().find(|r| r.index == 1).unwrap().track;
    click(1, 1.5, 2);
    assert_eq!(c.pending_row_play_track(), Some(artwork_track));
    let started = Instant::now();
    let mut reported = false;
    until(|| {
        pump(&view, &app, &c);
        if !reported && started.elapsed() > Duration::from_secs(2) {
            reported = true;
            eprintln!(
                "Waiting for keyboard-to-pointer playback: action={:?}, interaction={}, waiting={:?}, selection={}, error={:?}, queues={:?}",
                c.action.borrow().as_ref().map(Driver::diagnostic_state),
                c.interaction.borrow().diagnostic_state(),
                c.pending_row_play_track(),
                c.table.selection_ready(),
                c.error_message(),
                app.snapshot().map(|s| s.queues),
            );
        }
        !c.row_play_in_progress()
            && c.table.selection_ready()
            && app.snapshot().is_some_and(|s| {
                s.queues.current.is_some_and(|m| m.track == artwork_track)
            })
    });

    // Stop between the first capture and its grant is ordinary supersession.
    let error = c.error_message();
    click(0, 2.5, 2);
    assert!(c.interaction.borrow().row_play_session().is_some());
    admit(|| app.try_command(Command::Stop));
    let stop = app.transport_intent_epoch();
    assert!(stop > original.0 + 1);
    until(|| {
        pump(&view, &app, &c);
        c.interaction_close_ready()
            && c.action.borrow().is_none()
            && c.table.actions.borrow().capture_drained()
            && app.snapshot().is_some_and(|s| !s.queues.busy && !s.transport_stoppable)
    });
    assert_eq!(app.transport_intent_epoch(), stop);
    assert_eq!(c.error_message(), error);

    // Retiring a source scope before a ready capture appears must also retire
    // the interaction, so actions from the refreshed table can be admitted.
    click(2, 2.5, 2);
    assert!(c.interaction.borrow().row_play_session().is_some());
    let previous_scope = c.table.live.get().unwrap();
    c.scope_spec.borrow_mut().take();
    c.table.leave(&view);
    c.retire_field_rows(&view);
    until(|| {
        pump(&view, &app, &c);
        c.interaction_close_ready()
            && c.action.borrow().is_none()
            && c.table.actions.borrow().capture_drained()
            && c.table.live.get().is_some_and(|scope| scope != previous_scope)
    });
    assert_eq!(app.transport_intent_epoch(), stop);
    close(view, app, c);
}

#[test]
fn interaction_adapter_compatible_mirror_preserves_group_rows_checks_scope_focus_anchor() {
    use std::sync::atomic::Ordering;
    let (sandbox, db) = fixture(4, false);
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view, c) = open(&app);
    view.show().unwrap();
    check(&view, &app, &c, 1, true, 1);
    view.invoke_restore_interaction_control(2, 1, 2);
    view.window().take_snapshot().unwrap();
    let rows = view.get_group_values();
    let scope = c.groups.borrow().scope().unwrap();
    let model_id = rows.as_any() as *const dyn std::any::Any;
    let focused = (
        view.get_group_focused_index(),
        view.get_group_focused_region(),
    );
    let anchor = view.get_group_scroll_y();
    assert_eq!(focused, (1, 2));
    assert!(view.get_group_row_focus_active());
    let before = latest_snapshot(&app);
    let registry = before.fields.registry.clone().unwrap();
    let document = before.fields.registry_document.clone().unwrap();
    let gate = app.test_field_mirror_gate().unwrap();
    let hold = gate.arm();
    let mut preferences = before.queues.preferences.clone();
    preferences.launch_autoplay = !preferences.launch_autoplay;
    admit(|| app.try_queue_command(QueueCommand::Preferences {
        expected_revision: preferences.revision,
        draft: preferences.clone(),
    }));
    until(|| {
        pump(&view, &app, &c);
        view.window().take_snapshot().unwrap();
        gate.reached.load(Ordering::Acquire)
            && app
                .snapshot()
                .is_some_and(|s| s.fields.semantic_ready() && !s.fields.actions_current())
    });
    assert!(std::ptr::eq(
        model_id,
        view.get_group_values().as_any() as *const dyn std::any::Any
    ));
    assert_eq!(c.groups.borrow().scope(), Some(scope));
    assert_eq!(c.groups.borrow().checked(), 1);
    assert_eq!(
        (
            view.get_group_focused_index(),
            view.get_group_focused_region()
        ),
        focused
    );
    assert_eq!(view.get_group_scroll_y(), anchor);
    assert!(view.get_group_row_focus_active());
    assert!(Arc::ptr_eq(
        latest_snapshot(&app).fields.registry.as_ref().unwrap(),
        &registry
    ));
    drop(hold);
    until(|| {
        pump(&view, &app, &c);
        view.window().take_snapshot().unwrap();
        app.snapshot().is_some_and(|s| {
            s.fields.actions_current()
                && s.fields.registry_document.as_deref() != Some(document.as_ref())
        }) && c.groups.borrow().proof().is_some()
    });
    assert!(std::ptr::eq(
        model_id,
        view.get_group_values().as_any() as *const dyn std::any::Any
    ));
    assert_eq!(c.groups.borrow().scope(), Some(scope));
    assert_eq!(c.groups.borrow().checked(), 1);
    assert_eq!(
        (
            view.get_group_focused_index(),
            view.get_group_focused_region()
        ),
        focused
    );
    assert_eq!(view.get_group_scroll_y(), anchor);
    assert!(view.get_group_row_focus_active());
    drop(rows);
    close(view, app, c);
}

#[test]
fn interaction_adapter_queue_member_receipt_rejects_selected_queue_switch() {
    use crate::application::Command;
    use crate::playback::device::DevicePlayback;
    let sandbox = crate::test_support::Sandbox::new("queue-row-real-source-switch");
    let defaults=crate::eq_contract::EqDocument::default();
    let eq=defaults.apply_action(&crate::eq_contract::ProfileAction::SetReplayGainMode {
        profile:defaults.active_profile_id,mode:crate::eq_contract::ReplayGainMode::Disabled,
    }).unwrap();
    crate::settings::save_settings(&sandbox.paths,&crate::settings::Settings {eq,..Default::default()}).unwrap();
    let music = crate::import::tests::music(&sandbox);
    for index in 1..=2 {
        crate::import::tests::recovery_long_wave(&music.join(format!("generated-{index}.wav")));
    }
    let trace = Arc::new(retirement_output::Trace::default());
    let sink = trace.clone();
    let app = Rc::new(Application::spawn_with_factory(sandbox.paths.clone(), move |engine, request| {
        let sink = sink.clone();
        DevicePlayback::with_output_factory(engine, request.endpoint, Box::new(move |_, generation| {
            Ok((crate::platform::output_events::Factory::wrap(retirement_output::Factory { trace:sink.clone(),generation }),retirement_output::signals()))
        }))
    }).unwrap());
    until(|| app.snapshot().is_some_and(|s| s.state==ApplicationState::Ready && s.fields.ready()));
    admit(|| app.try_command(Command::Import(music.clone())));
    until(|| app.snapshot().is_some_and(|s| s.import.finished() && s.import.retired && s.count==2));
    let view=crate::ui::tests::isolated_component();
    view.window().set_size(slint::PhysicalSize::new(1100,800));
    view.set_ready(true);
    let c=Coordinator::attach(&view,app.clone(),Rc::new(ContinuousModel::new()));
    let mut ids=Vec::new();
    for (name,track) in [("Original row Queue",1),("Other Queue",2)] {
        let ticket = admit(|| app.try_queue_command(QueueCommand::Create(CollectionName::new(name).unwrap())));
        until(|| {pump(&view,&app,&c);app.snapshot().is_some_and(|s|s.queues.acknowledgment.is_some_and(|a|a.ticket==ticket && a.outcome==QueueOutcome::Completed) && s.queues.rows.iter().any(|r|r.name.as_ref()==name))});
        let stamp=latest_snapshot(&app).queues.rows.iter().find(|r|r.name.as_ref()==name).unwrap().stamp;
        let ticket = admit(|| app.try_queue_command(QueueCommand::Append { stamp, track: TrackId::new(track).unwrap() }));
        until(|| {pump(&view,&app,&c);app.snapshot().is_some_and(|s|s.queues.acknowledgment.is_some_and(|a|a.ticket==ticket && a.outcome==QueueOutcome::Completed))});
        let CollectionId::Queue(id)=stamp.id else {unreachable!()};
        ids.push(id);
    }
    let (a_id,b_id)=(ids[0],ids[1]);
    let selected_a = admit(|| app.try_queue_command(QueueCommand::Select(a_id)));
    until(|| {
        pump(&view, &app, &c);
        c.queue_display
            .row_data(0)
            .is_some_and(|r| !r.token.is_empty())
            && app
                .snapshot()
                .is_some_and(|s| s.queues.selected == Some(a_id)
                    && s.queues.acknowledgment.is_some_and(|ack| ack.ticket == selected_a
                        && ack.outcome == QueueOutcome::Completed))
    });
    let token = c.queue_display.row_data(0).unwrap().token;
    let key = view.invoke_queue_member_begin(token.clone());
    assert!(!key.is_empty());
    let selected_b = admit(|| app.try_queue_command(QueueCommand::Select(b_id)));
    until(|| {
        pump(&view, &app, &c);
        app.snapshot()
            .is_some_and(|s| s.queues.selected == Some(b_id)
                && s.queues.acknowledgment.is_some_and(|ack| ack.ticket == selected_b
                    && ack.outcome == QueueOutcome::Completed))
            && c.queue_display.capture_member(&token).is_none()
    });
    let command = app.test_latest_command_id();
    assert!(!view.invoke_queue_member_consume(key, token));
    assert_eq!(
        app.test_latest_command_id(),
        command,
        "A stale Down must not emit PlayMember or a second Play"
    );
    until(|| {pump(&view,&app,&c);c.queue_display.row_data(0).is_some_and(|r|!r.token.is_empty())});
    let token=c.queue_display.row_data(0).unwrap().token;
    let key=view.invoke_queue_member_begin(token.clone());
    assert!(!key.is_empty());
    assert!(view.invoke_queue_member_consume(key.clone(),token.clone()));
    let played=app.test_latest_command_id();
    assert!(!view.invoke_queue_member_consume(key,token));
    assert_eq!(app.test_latest_command_id(),played);
    until(|| {pump(&view,&app,&c);app.snapshot().is_some_and(|s|
        s.queues.acknowledgment.is_some_and(|a|a.ticket==QueueTicket(played) && a.outcome==QueueOutcome::Completed)
        && s.queues.selected==Some(b_id) && s.queues.current.is_some_and(|m|m.track==TrackId::new(2).unwrap())
        && s.playback.as_ref().is_some_and(|p|p.state==crate::playback::device::DeviceState::Playing))});
    let original = latest_snapshot(&app).playback.as_ref().unwrap().generation;
    until(|| app.test_active_boundary_generation() == Some(original));
    // Repeat the actual current-row gesture through the ordinary activated
    // Application initializer: fresh zero-start, same selected Queue/member.
    let member = latest_snapshot(&app).queues.current.unwrap();
    trace.freeze_consumption.store(true, std::sync::atomic::Ordering::Release);
    until(|| {pump(&view,&app,&c);c.queue_display.row_data(0).is_some_and(|r|!r.token.is_empty())});
    let token = c.queue_display.row_data(0).unwrap().token;
    let key = view.invoke_queue_member_begin(token.clone());
    assert!(view.invoke_queue_member_consume(key, token));
    let restart_started = Instant::now();
    let mut restart_reported = false;
    until(|| {pump(&view,&app,&c);app.snapshot().is_some_and(|s| {
        if !restart_reported && restart_started.elapsed() > Duration::from_secs(1) {
            restart_reported = true;
            eprintln!("ACTIVATION_RESTART_DIAGNOSTIC original={original} expected_member={member:?} queue={:?} playback={:?} error={:?} registration={:?}",
                s.queues,s.playback,s.error,app.test_active_boundary_generation());
        }
        s.queues.selected == Some(b_id) && s.queues.current.is_none()
        && s.queues.target == Some(member.track)
        && s.playback.as_ref().is_some_and(|p|p.generation != original
            && p.state == crate::playback::device::DeviceState::Playing
            && p.position_frames == 0
            && (!p.clock_available || p.played_position_frames == 0))})});
    let current = latest_snapshot(&app).playback.as_ref().unwrap().generation;
    until(|| app.test_active_boundary_generation() == Some(current));
    assert!(!latest_snapshot(&app).queues.rows.iter().any(|row|row.temporary));
    println!("ACTIVATED_DEFAULT_MEMBER original={original} restarted={current} admitted_frame=0 same_queue=true current_unconsumed=true");
    trace.freeze_consumption.store(false, std::sync::atomic::Ordering::Release);
    until(|| {pump(&view,&app,&c);app.snapshot().is_some_and(|s|
        s.queues.selected == Some(b_id) && s.queues.current == Some(member)
            && s.playback.as_ref().is_some_and(|p|p.generation == current && p.played_position_frames > 0))});
    admit(|| app.try_command(Command::Pause));
    until(|| {pump(&view,&app,&c);app.snapshot().is_some_and(|s|s.playback.as_ref().is_some_and(|p|p.state==crate::playback::device::DeviceState::Paused))});
    let stationary=c.queue_display.current_target().unwrap();
    let command=app.test_latest_command_id();
    view.set_lyric_follow_seconds(1);
    let reveals=c.queue_follow_probe().1;
    view.invoke_queue_manual_activity();
    assert!(c.queue_follow_probe().0.is_some() && c.queue_follow_probe().2);
    until(|| {pump(&view,&app,&c);let (deadline,count,running)=c.queue_follow_probe();deadline.is_none() && !running && count>reveals});
    assert_eq!(c.queue_display.current_target(),Some(stationary));
    assert_eq!(app.test_latest_command_id(),command,"Stationary follow must not issue playback commands");
    let revealed=c.queue_follow_probe().1;
    for _ in 0..30 {pump(&view,&app,&c);slint::platform::update_timers_and_animations();}
    assert_eq!(c.queue_follow_probe(),(None,revealed,false),"Finite follow must settle without an idle timer");
    close(view, app, c);
    assert_eq!(trace.active.load(std::sync::atomic::Ordering::Acquire),0);
}

#[test]
fn interaction_adapter_search_scope_keeps_intent_document_across_unpresented_mirror_ack() {
    use std::sync::atomic::Ordering;
    let (sandbox, db) = fixture(4, false);
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view, c) = open(&app);
    view.invoke_navigate(0);
    until(|| {
        pump(&view, &app, &c);
        c.table.selection_ready()
            && c.table.summary_current.get()
            && !view.get_field_search_context().is_empty()
    });
    let original = c.field_document().unwrap();
    view.invoke_field_search("A".into(), view.get_field_search_context());
    // Resolve a contended snapshot read without dispatching the new scope.
    c.observe_fields(&view, &latest_snapshot(&app));
    assert_eq!(c.fields.query.borrow().search(), "a");
    let gate = app.test_field_mirror_gate().unwrap();
    let hold = gate.arm();
    let mut prefs = latest_snapshot(&app).queues.preferences.clone();
    prefs.launch_autoplay = !prefs.launch_autoplay;
    admit(|| app.try_queue_command(QueueCommand::Preferences {
        expected_revision: prefs.revision,
        draft: prefs.clone(),
    }));
    // Deliberately do not present between the original query intent and ACK.
    // Dispatch must not sample a new proof to rescue this unsent old intent.
    until(|| {
        gate.reached.load(Ordering::Acquire)
            && app.snapshot().is_some_and(|s| !s.fields.actions_current())
    });
    drop(hold);
    until(|| {
        app.snapshot().is_some_and(|s| {
            s.fields.actions_current() && s.fields.action_proof() != Some(original)
        })
    });
    until(|| {
        pump(&view, &app, &c);
        view.get_error_message().contains("Superseded")
    });
    assert!(c.table.live.get().is_none());
    assert!(c.table.actions.borrow().scope().is_none());
    close(view, app, c);
}

#[test]
fn interaction_adapter_exceptional_receipt_joins_original_owner_driver_source_and_close() {
    use std::sync::atomic::Ordering;
    let (sandbox, db) = fixture(4, false);
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view,c)=open(&app);
    let gate=app.test_prepared_command_gate();
    let hold=gate.arm();
    let row=view.get_group_values().row_data(0).unwrap();
    view.invoke_group_action(row.token,1,view.get_group_scope(),view.get_group_display());
    until(|| {pump(&view,&app,&c);view.get_destination_picker_open() && view.get_picker_source_ready()});
    let session=view.get_picker_session();
    let name="Accepted then superseded original action";
    view.invoke_picker_draft_edited(session.clone(),crate::ui::DestinationKind::Queue,name.into());
    let submit=view.invoke_picker_issue_request(session.clone());
    view.invoke_picker_create(session,crate::ui::DestinationKind::Queue,name.into(),submit);
    until(|| {pump(&view,&app,&c);gate.reached.load(Ordering::Acquire)});
    let ticket=c.action.borrow().as_ref().unwrap().ticket();
    assert_eq!(c.action.borrow().as_ref().unwrap().service_readiness(&app),ServiceReadiness::AwaitAcknowledgment);
    admit(|| app.try_command(crate::application::Command::Stop));
    view.set_closing(true);
    c.begin_close(&view);
    assert!(!c.close_ready());
    drop(hold);
    // Observe the original producer before allowing the root to consume its
    // matching ACK/receipt. No scalar or newer Queue head is substituted.
    let mut original=None;
    until(|| {original=app.queue_preparation_terminal_receipt(ticket);original.is_some()});
    let original=original.unwrap();
    assert_eq!(original.ticket(),ticket);
    assert_eq!(original.outcome(),kouphonic::collections::SnapshotOutcome::Retired(None));
    assert_eq!(c.action.borrow().as_ref().unwrap().ticket(),ticket);
    pump(&view,&app,&c);
    assert!(c.interaction_receipt_pending(),"The first producer ACK only requests original consumption");
    until(|| {pump(&view,&app,&c);c.close_ready() && c.interaction_close_ready() && !c.interaction_receipt_pending()});
    assert!(c.action.borrow().is_none());
    assert!(c.groups.borrow().capture_idle());
    assert!(app.queue_preparation_terminal_receipt(ticket).is_none());
    assert!(app.acknowledge_queue_preparation_terminal_receipt(original).is_ok());
    close(view,app,c);
    let db=Database::open(sandbox.paths.clone()).unwrap();
    assert!(!db.queue_catalog().unwrap().iter().any(|r|r.name.as_str()==name));
    db.close().unwrap();
}

// Actual root/row gesture/wheel; the same function is overlaid into both graphs.
#[test]
fn queue_root_wheel_travel_hydration_shared_idle_latest_consumed() {
    use crate::application::Command;
    use crate::playback::device::{DevicePlayback,DeviceState};
    use slint::platform::{PointerEventButton,WindowEvent};
    use slint::private_unstable_api::re_exports::{AccessibleStringProperty,ItemRc,WindowInner};
    use std::sync::atomic::Ordering;
    const COUNT:usize=384;
    fn render(view:&MainWindow) {slint::platform::update_timers_and_animations();let _=view.window().take_snapshot().unwrap();}
    fn run_for(view:&MainWindow,app:&Application,c:&Coordinator,ms:u64) {
        let start=Instant::now();let mut presentation=Instant::now();let mut frame=Instant::now();
        pump(view,app,c);render(view);
        while start.elapsed()<Duration::from_millis(ms) {
            slint::platform::update_timers_and_animations();
            if presentation.elapsed()>=Duration::from_millis(100) {pump(view,app,c);presentation=Instant::now();}
            if frame.elapsed()>=Duration::from_millis(16) {render(view);frame=Instant::now();}
            std::thread::sleep(Duration::from_millis(1));
        }
        pump(view,app,c);render(view);
    }
    fn point(view:&MainWindow)->(slint::LogicalPosition,[f32;4]) {
        let mut stack=vec![ItemRc::new_root(WindowInner::from_pub(view.window()).component())];
        while let Some(item)=stack.pop() {
            if item.is_visible() && item.accessible_string_property(AccessibleStringProperty::Label).as_deref()==Some("Queue tracks") {
                let rect=item.geometry();let origin=item.map_to_window(rect.origin);let unit=view.get_queue_row_height();
                assert!(rect.size.width>52. && rect.size.height>unit*4.,"Overflowing actual rows precondition");
                return (slint::LogicalPosition::new(origin.x+24.,origin.y+unit*2.5),[origin.x,origin.y,rect.size.width,rect.size.height]);
            }
            let mut child=item.first_child();while let Some(item)=child {child=item.next_sibling();stack.push(item);}
        }
        panic!("No visible actual Queue tracks owner");
    }
    fn record(stage:&str,start:Instant,view:&MainWindow,app:&Application,c:&Coordinator,delta:f32,expected:f32) {
        let (point,rect)=point(view);let snapshot=latest_snapshot(&app);let unit=view.get_queue_row_height();
        let rank=(-view.get_queue_scroll_y()/unit).floor().max(0.) as usize;
        let row=c.queue_display.row_data(rank);
        println!("ROOT_WHEEL {}",serde_json::json!({"stage":stage,"elapsed_ms":start.elapsed().as_millis(),"point":[point.x,point.y],"rect":rect,"delta":delta,"y":view.get_queue_scroll_y(),"expected_y":expected,"viewport":[view.get_queue_viewport_width(),view.get_queue_viewport_height()],"content":view.get_queue_content_height(),"unit":unit,"count":c.queue_display.row_count(),"leading_rank":rank,"token":row.as_ref().map(|r|r.token.as_str()),"title":row.as_ref().map(|r|r.title.as_str()),"current":format!("{:?}",snapshot.queues.current),"display_current":format!("{:?}",snapshot.queues.display_current()),"requested_target":format!("{:?}",snapshot.queues.target),"follow_target":format!("{:?}",c.queue_display.current_target()),"follow":c.queue_follow_probe(),"key":c.queue_follow_key_for_test(),"member_interactive":view.get_queue_member_interactive(),"queue_busy":c.queue_display.busy(),"queue_available":view.get_queue_available(),"command":app.test_latest_command_id(),"ack":format!("{:?}",snapshot.queues.acknowledgment),"page_budget_bytes":app.collection_page_budget().metrics().reserved_bytes}));
    }
    fn wheel(view:&MainWindow,delta:f32) {
        let (p,_)=point(view);view.window().dispatch_event(WindowEvent::PointerScrolled{position:p,delta_x:0.,delta_y:delta});
    }
    fn expected(view:&MainWindow,start:f32,delta:f32)->f32 {(start+delta).clamp((view.get_queue_viewport_height()-view.get_queue_content_height()).min(0.),0.)}
    // Preserve this generated installation, fixture and DB for exact readback.
    let sandbox=std::mem::ManuallyDrop::new(crate::test_support::Sandbox::new("queue-root-wheel"));
    println!("ROOT_WHEEL_FIXTURE {}",sandbox.paths.root().display());
    let defaults=crate::eq_contract::EqDocument::default();
    let eq=defaults.apply_action(&crate::eq_contract::ProfileAction::SetReplayGainMode{profile:defaults.active_profile_id,mode:crate::eq_contract::ReplayGainMode::Disabled}).unwrap();
    let mut settings=crate::settings::Settings{eq,..Default::default()};settings.lyrics.follow_inactivity_seconds=3;
    crate::settings::save_settings(&sandbox.paths,&settings).unwrap();
    let music=crate::import::tests::music(&sandbox);
    let frames=2000u32;let mut wave=b"RIFF".to_vec();wave.extend((36+frames*4).to_le_bytes());wave.extend(b"WAVEfmt ");wave.extend(16u32.to_le_bytes());wave.extend(1u16.to_le_bytes());wave.extend(2u16.to_le_bytes());wave.extend(48000u32.to_le_bytes());wave.extend(192000u32.to_le_bytes());wave.extend(4u16.to_le_bytes());wave.extend(16u16.to_le_bytes());wave.extend(b"data");wave.extend((frames*4).to_le_bytes());wave.resize(44+frames as usize*4,0);
    for index in 1..=COUNT {std::fs::write(music.join(format!("generated-{index:04}.wav")),&wave).unwrap();}
    std::fs::write(sandbox.paths.root().join("GENERATED_FIXTURE.json"),serde_json::to_vec_pretty(&serde_json::json!({"count":COUNT,"frames_per_file":frames,"bytes_per_file":wave.len(),"format":"generated stereo PCM16 WAV 48000Hz zero samples","follow_seconds":3})).unwrap()).unwrap();
    let trace=Arc::new(retirement_output::Trace::default());let sink=trace.clone();
    let app=Rc::new(Application::spawn_with_factory(sandbox.paths.clone(),move|engine,request|{let sink=sink.clone();DevicePlayback::with_output_factory(engine,request.endpoint,Box::new(move|_,generation|Ok((crate::platform::output_events::Factory::wrap(retirement_output::Factory{trace:sink.clone(),generation}),retirement_output::signals()))))}).unwrap());
    // Match the established real-source fixture: import before Coordinator takes
    // presentation ownership. Its external field projection does not publish the
    // legacy Application count used by this import-readiness precondition.
    let setup=std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        until(||app.snapshot().is_some_and(|s|s.state==ApplicationState::Ready && s.fields.ready()));
        admit(|| app.try_command(Command::Import(music.clone())));
        let mut diagnostic=Instant::now();
        until(|| {let ready=app.snapshot().is_some_and(|s| {
            if diagnostic.elapsed()>Duration::from_secs(1) {println!("ROOT_WHEEL_IMPORT_PROGRESS count={} import={:?} error={:?}",s.count,s.import,s.error);diagnostic=Instant::now();}
            s.import.finished() && s.import.retired && s.count==COUNT as u64
        });ready});
        println!("ROOT_WHEEL_IMPORT count={COUNT} retired=true");
    }));
    if let Err(error)=setup {app.request_close();until(||app.is_finished());Rc::try_unwrap(app).ok().unwrap().join().unwrap();println!("ROOT_WHEEL_SETUP_CLOSE application_join=true");std::panic::resume_unwind(error);}
    app.request_close();until(||app.is_finished());Rc::try_unwrap(app).ok().unwrap().join().unwrap();
    println!("ROOT_WHEEL_IMPORT_CLOSE application_join=true");
    let db=Database::open(sandbox.paths.clone()).unwrap();
    let mut stamp=db.create_user_queue(CollectionName::new("Generated root wheel Queue").unwrap()).unwrap();
    for track in 1..=COUNT {stamp=db.append_member(stamp,TrackId::new(track as i64).unwrap()).unwrap();}
    let id=stamp.id;db.close().unwrap();println!("ROOT_WHEEL_QUEUE_FIXTURE count={COUNT} db_close=true");
    let sink=trace.clone();
    let app=Rc::new(Application::spawn_with_factory(sandbox.paths.clone(),move|engine,request|{let sink=sink.clone();DevicePlayback::with_output_factory(engine,request.endpoint,Box::new(move|_,generation|Ok((crate::platform::output_events::Factory::wrap(retirement_output::Factory{trace:sink.clone(),generation}),retirement_output::signals()))))}).unwrap());
    let view=crate::ui::tests::isolated_component();view.set_ready(true);view.set_lyric_follow_seconds(3);view.set_collection_motion(true);view.set_motion_speed_index(0);
    let c=Coordinator::attach(&view,app.clone(),Rc::new(ContinuousModel::new()));view.show().unwrap();view.window().set_size(slint::PhysicalSize::new(1280,800));
    let result=std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {

        until(||{pump(&view,&app,&c);app.snapshot().is_some_and(|s|s.state==ApplicationState::Ready && s.fields.ready() && s.queues.rows.iter().any(|r|r.stamp.id==id))});
        let CollectionId::Queue(queue)=id else{unreachable!()};
        let ticket = admit(|| app.try_queue_command(QueueCommand::Select(queue)));
        until(||{pump(&view,&app,&c);app.snapshot().is_some_and(|s|s.queues.selected==Some(queue) && s.queues.acknowledgment.is_some_and(|a|a.ticket==ticket && a.outcome==QueueOutcome::Completed))});
        let stamp=latest_snapshot(&app).queues.rows.iter().find(|r|r.stamp.id==id).unwrap().stamp;
        let middle=crate::collections::CollectionMember{ordinal:(COUNT/2) as u64,track:TrackId::new((COUNT/2+1) as i64).unwrap()};
        admit(|| app.try_queue_command(QueueCommand::PlayMember { stamp, member: middle }));
        until(||{pump(&view,&app,&c);app.snapshot().is_some_and(|s|s.queues.current==Some(middle) && s.playback.as_ref().is_some_and(|p|p.state==DeviceState::Playing && p.played_position_frames>0))});
        admit(|| app.try_command(Command::Pause));
        until(||{pump(&view,&app,&c);app.snapshot().is_some_and(|s|s.playback.as_ref().is_some_and(|p|p.state==DeviceState::Paused))});
        run_for(&view,&app,&c,450);
        assert_eq!(c.queue_display.row_count(),COUNT);assert!(c.queue_display.current_target().is_some());
        until(||{pump(&view,&app,&c);render(&view);let rank=(-view.get_queue_scroll_y()/view.get_queue_row_height()).floor().max(0.) as usize;c.queue_display.row_data(rank+2).is_some_and(|r|!r.token.is_empty()) && view.get_queue_member_interactive()});
        let before_click=app.test_latest_command_id();let (p,_)=point(&view);
        for event in [WindowEvent::PointerMoved{position:p},WindowEvent::PointerPressed{position:p,button:PointerEventButton::Left},WindowEvent::PointerReleased{position:p,button:PointerEventButton::Left}] {view.window().dispatch_event(event);}
        until(||{pump(&view,&app,&c);app.test_latest_command_id()>before_click && app.snapshot().is_some_and(|s|s.queues.current.is_some() && s.playback.as_ref().is_some_and(|p|p.state==DeviceState::Playing && p.played_position_frames>0))});
        admit(|| app.try_command(Command::Pause));until(||{pump(&view,&app,&c);app.snapshot().is_some_and(|s|s.playback.as_ref().is_some_and(|p|p.state==DeviceState::Paused))});
        run_for(&view,&app,&c,450);assert!(c.queue_follow_key_for_test().is_empty());
        let start=Instant::now();let command=app.test_latest_command_id();let reveals=c.queue_follow_probe().1;
        let y=view.get_queue_scroll_y();let target=expected(&view,y,-120.);record("dispatch-after-down-up",start,&view,&app,&c,-120.,target);wheel(&view,-120.);render(&view);record("first-post-event",start,&view,&app,&c,-120.,target);
        run_for(&view,&app,&c,250);record("first-recurring-present",start,&view,&app,&c,-120.,target);
        assert!(c.queue_follow_probe().0.is_some(),"Real wheel must reach the original manual owner");
        assert!((view.get_queue_scroll_y()-target).abs()<1.,"Stationary full first-wheel travel");assert_eq!(c.queue_follow_probe().1,reveals);assert_eq!(app.test_latest_command_id(),command);
        let deadline=c.queue_follow_probe().0.unwrap();let y=view.get_queue_scroll_y();let target=expected(&view,y,-120.);wheel(&view,-120.);run_for(&view,&app,&c,250);record("same-position-burst",start,&view,&app,&c,-120.,target);
        assert!((view.get_queue_scroll_y()-target).abs()<1.,"Full ancestor-captured burst travel");assert!(c.queue_follow_probe().0.unwrap()>deadline);
        let old_rank=(-view.get_queue_scroll_y()/view.get_queue_row_height()).floor() as usize;
        let delta=-view.get_queue_row_height()*140.;let y=view.get_queue_scroll_y();let target=expected(&view,y,delta);wheel(&view,delta);run_for(&view,&app,&c,300);record("cross-page-settled",start,&view,&app,&c,delta,target);
        assert!((view.get_queue_scroll_y()-target).abs()<1.,"Full page-crossing wheel travel");let rank=(-view.get_queue_scroll_y()/view.get_queue_row_height()).floor() as usize;assert_ne!(old_rank/128,rank/128);
        until(||{pump(&view,&app,&c);render(&view);c.queue_display.row_data(rank).is_some_and(|r|!r.token.is_empty() && !r.title.is_empty())});record("cross-page-hydrated",start,&view,&app,&c,delta,target);
        let y=view.get_queue_scroll_y();let target=expected(&view,y,-120.);wheel(&view,-120.);run_for(&view,&app,&c,25);view.window().set_size(slint::PhysicalSize::new(1320,840));run_for(&view,&app,&c,300);record("geometry-during-wheel",start,&view,&app,&c,-120.,target);
        assert!((view.get_queue_scroll_y()-target).abs()<1.,"Geometry reconciliation must not truncate user wheel travel");assert_eq!(c.queue_follow_probe().1,reveals);assert_eq!(app.test_latest_command_id(),command);
        let stationary=c.queue_display.current_target().unwrap();
        until(||{pump(&view,&app,&c);render(&view);let (deadline,count,running)=c.queue_follow_probe();deadline.is_none() && !running && count>reveals && c.queue_follow_key_for_test().is_empty()});
        record("paused-shared-idle-return",start,&view,&app,&c,0.,view.get_queue_scroll_y());assert_eq!(c.queue_display.current_target(),Some(stationary));assert_eq!(app.test_latest_command_id(),command);
        let returned=c.queue_follow_probe().1;run_for(&view,&app,&c,250);assert_eq!(c.queue_follow_probe(),(None,returned,false));
        // Resume actual source/output, scroll, then freeze only the fake endpoint
        // after a naturally acknowledged later member. No display/current injection.
        admit(|| app.try_command(Command::Play));
        until(||{pump(&view,&app,&c);app.snapshot().is_some_and(|s|s.playback.as_ref().is_some_and(|p|p.state==DeviceState::Playing) && s.queues.current.is_some())});
        let first=latest_snapshot(&app).queues.current.unwrap();let playing_command=app.test_latest_command_id();let playing_reveals=c.queue_follow_probe().1;
        // This leg includes another real source open and SQL boundary under
        // load. Keep the shorter interval above for ordinary wheel checks.
        view.set_lyric_follow_seconds(8);
        wheel(&view,-120.);run_for(&view,&app,&c,250);
        until(||{pump(&view,&app,&c);app.snapshot().is_some_and(|s|s.queues.current.is_some_and(|m|m!=first))});
        trace.freeze_consumption.store(true,Ordering::Release);let latest=latest_snapshot(&app).queues.current.unwrap();
        assert!(c.queue_follow_probe().0.is_some(),"A later consumed member must arrive during the real shared manual interval");
        record("playing-later-consumed-away",start,&view,&app,&c,-120.,view.get_queue_scroll_y());
        until(||{pump(&view,&app,&c);render(&view);let (deadline,count,running)=c.queue_follow_probe();
            let settled=c.queue_display.current_target().is_some_and(|target| {
                let wanted=-(target.rank as f32*view.get_queue_row_height()+view.get_queue_row_height()/2.-view.get_queue_viewport_height()/2.).clamp(0.,(view.get_queue_content_height()-view.get_queue_viewport_height()).max(0.));
                target.member==latest && (view.get_queue_scroll_y()-wanted).abs()<1.
            });
            deadline.is_none() && !running && count>playing_reveals && c.queue_follow_key_for_test().is_empty() && settled
        });
        let target=c.queue_display.current_target().unwrap();assert_eq!(target.member,latest);
        let wanted=-(target.rank as f32*view.get_queue_row_height()+view.get_queue_row_height()/2.-view.get_queue_viewport_height()/2.).clamp(0.,(view.get_queue_content_height()-view.get_queue_viewport_height()).max(0.));
        record("playing-latest-shared-idle-return",start,&view,&app,&c,0.,wanted);assert!((view.get_queue_scroll_y()-wanted).abs()<1.);assert_eq!(app.test_latest_command_id(),playing_command);
        let returned=c.queue_follow_probe().1;run_for(&view,&app,&c,250);assert_eq!(c.queue_follow_probe(),(None,returned,false));
    }));
    trace.freeze_consumption.store(false,Ordering::Release);trace.release.store(true,Ordering::Release);
    close(view,app,c);assert_eq!(trace.active.load(Ordering::Acquire),0);
    println!("ROOT_WHEEL_CLOSE original_coordinator=true application_join=true renderer_retired=true active_outputs=0");
    if let Err(error)=result {std::panic::resume_unwind(error);}
}

#[test]
fn interaction_adapter_recovery_deleted_sources_failed_play_retires_original_receipt() {
    let sandbox = crate::test_support::Sandbox::new("deleted-synthetic-folder");
    let folder = sandbox.paths.root().join("generated-music-音楽");
    std::fs::create_dir(&folder).unwrap();
    let files = [folder.join("one.wav"), folder.join("two.wav")];
    for path in &files {
        std::fs::write(path, crate::test_support::extensible_wav::pcm16(2,3)).unwrap();
    }
    // Import and close an actual first Application before deleting only these
    // test-owned files. No renderer or endpoint is required for this leg.
    let first = Application::start_at(sandbox.paths.clone()).unwrap();
    until(|| first.snapshot().is_some_and(|s| s.state == ApplicationState::Ready && s.fields.ready()));
    first.try_command(crate::application::Command::ImportSource {
        kind: crate::worker::SourceKind::Folder, path: folder.clone(),
    }).unwrap();
    until(|| first.snapshot().is_some_and(|s| s.import.request_id > 0 && s.import.finished()));
    assert_eq!(latest_snapshot(&first).import.committed,2);
    first.request_close();
    until(|| first.is_finished());
    first.join().unwrap();
    for path in &files { std::fs::remove_file(path).unwrap(); }
    // Any output factory call would be a regression: missing input must fail
    // before physical endpoint creation.
    let app = Rc::new(Application::spawn_with_factory(sandbox.paths.clone(), |_,_| {
        panic!("Deleted synthetic input must never open an audio endpoint")
    }).unwrap());
    until(|| app.snapshot().is_some_and(|s| s.state == ApplicationState::Ready && s.fields.ready()));
    let view = crate::ui::tests::isolated_component();
    view.window().set_size(slint::PhysicalSize::new(1100,800));
    view.set_ready(true);
    let c = Coordinator::attach(&view,app.clone(),Rc::new(ContinuousModel::new()));
    view.show().unwrap();
    view.invoke_navigate(0);
    until(|| {
        pump(&view,&app,&c);
        view.window().take_snapshot().unwrap();
        c.fields.rows.row_count() == 2 && c.table.live.get().is_some() && c.table.selection_ready() && !c.table.visible.borrow().is_empty()
    });
    assert!(view.get_collection_recovery_notice().is_empty(),"Restart alone must preserve offline membership without recovery");
    let scope = c.table.live.get().unwrap();
    let track = c.table.visible.borrow().first().unwrap().track;
    c.request_ui_interaction(interaction_actions::SourceSelector::TrackRow {scope,track},
        interaction_actions::InteractionAction::Play,100,c.field_document());
    let start = Instant::now();
    loop {
        pump(&view,&app,&c);
        if c.action.borrow().is_none() && c.interaction_close_ready() { break; }
        if start.elapsed() > Duration::from_secs(8) {
            eprintln!("FAILED_SOURCE_DRIVER {:?}",c.action.borrow().as_ref().map(|d|d.diagnostic_state()));
            eprintln!("FAILED_SOURCE_INTERACTION {}",c.interaction.borrow().diagnostic_state());
            eprintln!("FAILED_SOURCE_RECEIPT {:?}",latest_snapshot(&app).queues.terminal_receipt);
            eprintln!("FAILED_SOURCE_CLOSE {:?}",c.close_blocked());
            panic!("Missing-source action did not retire its original receipt");
        }
        slint::platform::update_timers_and_animations();
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(view.get_collection_recovery_notice().is_empty());
    assert!(latest_snapshot(&app).error.is_some(),"source failure remains visible after cleanup");
    close(view,app,c);
    let db = Database::open(sandbox.paths.clone()).unwrap();
    assert_eq!(db.count(&Query::new("",Direction::Ascending).unwrap()).unwrap(),2,"offline rows are retained");
    db.close().unwrap();
}
#[test]
fn interaction_adapter_recovery_source_lookup_failure_retires_original_receipt() {
    // These explicit generated offline rows have no admitted playable source.
    // The real SQL lookup returns InvalidSource; no output can be opened.
    let (sandbox, db) = fixture(4,false);
    db.close().unwrap();
    let app = Rc::new(Application::spawn_with_factory(sandbox.paths.clone(), |_,_| {
        panic!("Unadmitted synthetic input must never open an audio endpoint")
    }).unwrap());
    let (view,c) = open(&app);
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let row = view.get_group_values().row_data(0).unwrap();
        view.invoke_group_action(row.token, 0, view.get_group_scope(), view.get_group_display());
        let start = Instant::now();
        loop {
            pump(&view, &app, &c);
            let error = app.snapshot().and_then(|snapshot| snapshot.error);
            if error.is_some() && c.action.borrow().is_none() && c.interaction_close_ready() {
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(8),
                "Expected source lookup failure and original retirement; Driver {:?}; interaction {}; error {error:?}; frontend {:?}; section {} group {} checked {}",
                c.action.borrow().as_ref().map(|d| d.diagnostic_state()),
                c.interaction.borrow().diagnostic_state(),
                c.last_error.borrow().as_ref().map(|e| &e.message),
                view.get_section(),
                view.get_group_tracks(),
                c.checked.get(),
            );
            slint::platform::update_timers_and_animations();
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(view.get_collection_recovery_notice().is_empty());
        assert!(c.groups.borrow().capture_idle());
    }));
    close(view,app,c);
    if let Err(error) = outcome {
        std::panic::resume_unwind(error);
    }
    let db=Database::open(sandbox.paths.clone()).unwrap();
    assert_eq!(db.count(&Query::new("",Direction::Ascending).unwrap()).unwrap(),4);
    db.close().unwrap();
}
