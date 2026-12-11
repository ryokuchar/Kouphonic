// GPL-3.0-only. Test-only proposal for append into a frozen copy of
// dev/tests/group_checks_root.rs. Not a standalone Cargo target and not wired
// into live production/test modules. Requires the original private fixture,
// open/pump/close helpers; compile/run only after parent graph authorization.
// These root callback counterexamples do not claim native pointer coverage.

mod checkbox_pointer {
    use slint::ComponentHandle;
    use std::{cell::RefCell, rc::Rc};
    slint::slint! {
        import { PlaylistCheckBox } from "../../src/playlist_gestures.slint";
        export component CheckboxPointerHarness inherits Window {
            width:160px;height:50px;
            in-out property <bool> a;
            in-out property <bool> b;
            in-out property <bool> c;
            in-out property <string> b-target:"b";
            callback toggled(int,bool);
            PlaylistCheckBox {x:0px;y:0px;width:40px;height:40px;target:"a";revision:"page:1";context:"visit:1";checked:root.a;toggled(value)=>{root.toggled(0,value);}}
            PlaylistCheckBox {x:50px;y:0px;width:40px;height:40px;target:root.b-target;revision:"page:1";context:"visit:1";checked:root.b;toggled(value)=>{root.toggled(1,value);}}
            PlaylistCheckBox {x:100px;y:0px;width:40px;height:40px;target:"c";revision:"page:1";context:"visit:1";checked:root.c;toggled(value)=>{root.toggled(2,value);}}
        }
    }
    #[test]
    fn checkbox_r3_pointer_double_click_distinct_and_unrelated_projection() {
        struct Platform;
        impl slint::platform::Platform for Platform {
            fn create_window_adapter(
                &self,
            ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
                Ok(
                    slint::platform::software_renderer::MinimalSoftwareWindow::new(
                        slint::platform::software_renderer::RepaintBufferType::ReusedBuffer,
                    ),
                )
            }
        }
        slint::platform::set_platform(Box::new(Platform)).unwrap();
        let view = CheckboxPointerHarness::new().unwrap();
        view.window().set_size(slint::PhysicalSize::new(160, 50));
        view.show().unwrap();
        slint::platform::update_timers_and_animations();
        let _ = view.window().take_snapshot().unwrap();
        let events = Rc::new(RefCell::new(Vec::new()));
        let output = events.clone();
        let weak = view.as_weak();
        view.on_toggled(move |index, value| {
            output.borrow_mut().push((index, value));
            let view = weak.upgrade().unwrap();
            match index {
                0 => view.set_a(value),
                1 => view.set_b(value),
                _ => view.set_c(value),
            }
        });
        let pointer = |x: f32, down: bool| {
            use slint::platform::{PointerEventButton, WindowEvent};
            let position = slint::LogicalPosition::new(x, 20.0);
            view.window().dispatch_event(if down {
                WindowEvent::PointerPressed {
                    position,
                    button: PointerEventButton::Left,
                }
            } else {
                WindowEvent::PointerReleased {
                    position,
                    button: PointerEventButton::Left,
                }
            });
        };
        pointer(20.0, true);
        pointer(20.0, false);
        pointer(20.0, true);
        pointer(20.0, false);
        pointer(70.0, true);
        pointer(70.0, false);
        pointer(120.0, true);
        pointer(120.0, false);
        assert_eq!(
            &*events.borrow(),
            &[(0, true), (0, false), (1, true), (2, true)]
        );
        pointer(70.0, true);
        view.set_a(true);
        pointer(70.0, false);
        assert_eq!(
            events.borrow().last(),
            Some(&(1, false)),
            "unrelated projection must preserve B Down"
        );
        let count = events.borrow().len();
        pointer(70.0, true);
        view.set_b_target("replacement-b".into());
        pointer(70.0, false);
        assert_eq!(
            events.borrow().len(),
            count,
            "row replacement must still reject the old release"
        );
        view.hide().unwrap();
    }
}

fn checkbox_r3_settle(view: &MainWindow, app: &Application, c: &Coordinator) {
    until(|| {
        pump(view, app, c);
        c.groups.borrow().ready()
            && c.pending.borrow().is_empty()
            && c.deletion.borrow().startup_ready()
            && c.deletion.borrow().close_ready()
            && c.table.actions.borrow().capture_drained()
    });
    c.stop_continuation();
}
fn checkbox_r3_snapshot(app: &Application) -> ApplicationSnapshot {
    let mut snapshot = None;
    until(|| {
        snapshot = app.snapshot();
        snapshot.is_some()
    });
    snapshot.unwrap()
}

fn checkbox_r3_songs(view: &MainWindow, app: &Application, c: &Coordinator) {
    view.invoke_navigate(0);
    until(|| {
        pump(view, app, c);
        c.table.live.get().is_some()
            && c.table.visible.borrow().len() >= 3
            && c.table.visible.borrow().iter().all(|r| r.checked.is_some())
            && c.table.summary_current.get()
            && !c.table.unsettled()
            && c.pending.borrow().is_empty()
    });
    c.stop_continuation();
}

fn checkbox_r3_track_intent(
    view: &MainWindow,
    c: &Coordinator,
    slot: usize,
    shift: bool,
) -> crate::ui::SongPress {
    let row = c.table.visible.borrow()[slot];
    crate::ui::SongPress {
        valid: true,
        identity: format!("t:{}", row.track.get()).into(),
        index: row.index as i32,
        scope: view.get_table_scope(),
        display: view.get_table_display(),
        capture: "".into(),
        checked: row.checked.unwrap(),
        shift,
        action: 0,
    }
}

fn checkbox_r3_track_toggle(view: &MainWindow, c: &Coordinator, slot: usize, shift: bool) {
    let accepted = view.invoke_table_press_validate(checkbox_r3_track_intent(view, c, slot, shift));
    assert!(
        accepted.valid,
        "current track checkbox gesture must be admitted"
    );
    view.invoke_table_intent(accepted, 0.0, 0.0);
}

#[test]
fn checkbox_r3_root_tracks_burst_parity_and_fifo_shift_anchor() {
    let (sandbox, db) = fixture(4, false);
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view, c) = open(&app);
    checkbox_r3_settle(&view, &app, &c);
    checkbox_r3_songs(&view, &app, &c);
    let display = view.get_table_display();
    checkbox_r3_track_toggle(&view, &c, 0, false);
    let first = c.table.visible.borrow()[0].checked;
    checkbox_r3_track_toggle(&view, &c, 1, false);
    checkbox_r3_track_toggle(&view, &c, 0, false);
    let parity = c.table.visible.borrow()[0].checked;
    checkbox_r3_track_toggle(&view, &c, 2, true);
    let same_input_identity = view.get_table_display() == display;
    until(|| {
        pump(&view, &app, &c);
        c.table.summary_current.get() && !c.table.unsettled() && c.pending.borrow().is_empty()
    });
    let count = c.checked.get();
    let bits: Vec<_> = c
        .table
        .visible
        .borrow()
        .iter()
        .take(3)
        .map(|r| r.checked)
        .collect();
    close(view, app, c);
    assert_eq!(first, Some(true));
    assert_eq!(parity, Some(false));
    assert!(same_input_identity);
    assert_eq!(count, 3, "A-B-A must leave A as the explicit Shift anchor");
    assert_eq!(bits, vec![Some(true); 3]);
}

#[test]
fn checkbox_r3_root_track_unrelated_ack_preserves_held_b_press() {
    let (sandbox, db) = fixture(4, false);
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view, c) = open(&app);
    checkbox_r3_settle(&view, &app, &c);
    checkbox_r3_songs(&view, &app, &c);
    let a = c.table.visible.borrow()[0].track;
    checkbox_r3_track_toggle(&view, &c, 0, false);
    let (local, request, proof) = c.table.next_proved().unwrap();
    assert!(c.enqueue_proved(
        Client::Table,
        Route::Table(local, Some((a, true))),
        w::Request::Selection(request),
        proof
    ));
    c.dispatch();
    let held = checkbox_r3_take_client(&app, &c, Client::Table);
    assert!(held.admission.is_none() && held.result.is_ok());
    let descriptor = checkbox_r3_track_intent(&view, &c, 1, false);
    let ticket = view.invoke_table_press_begin(descriptor.clone());
    assert!(!ticket.is_empty());
    c.completion(&view, held);
    let mut current_snapshot = None;
    until(|| {
        current_snapshot = app.snapshot();
        current_snapshot.is_some()
    });
    c.publish_selection_state(&view, &current_snapshot.unwrap());
    let accepted = view.invoke_table_press_consume(ticket, descriptor);
    let valid = accepted.valid;
    if valid {
        view.invoke_table_intent(accepted, 0.0, 0.0);
    }
    until(|| {
        pump(&view, &app, &c);
        c.table.summary_current.get() && !c.table.unsettled() && c.pending.borrow().is_empty()
    });
    let count = c.checked.get();
    close(view, app, c);
    assert!(
        valid,
        "A's ACK must not retire B's unchanged original Down receipt"
    );
    assert_eq!(count, 2);
}

fn checkbox_r3_hold_group(app: &Application, c: &Coordinator) -> CollectionCompletion {
    checkbox_r3_hold_group_kind(app, c).0
}
fn checkbox_r3_take_client(
    app: &Application,
    c: &Coordinator,
    client: Client,
) -> CollectionCompletion {
    let mut held = None;
    let mut reported_unsent = false;
    until(|| {
        c.stop_continuation();
        // Busy/Full retains this exact unsent request. Retry only that known
        // nonadmission, preserving the sole original completion consumer.
        if c.pending
            .borrow()
            .iter()
            .any(|p| p.client == client && p.request.is_some())
        {
            if !reported_unsent {
                eprintln!("Manual owner wait progresses original unsent {client:?} request");
                reported_unsent = true;
            }
            c.dispatch();
        }
        held = app.take_collection_completion();
        assert!(
            held.is_some() || c.pending.borrow().iter().any(|p| p.client == client),
            "Original {client:?} request was consumed or definitively refused: {:?}",
            c.error_message()
        );
        held.is_some()
    });
    let held = held.unwrap();
    assert_eq!(held.client, client);
    held
}
fn checkbox_r3_take_group(app: &Application, c: &Coordinator) -> CollectionCompletion {
    checkbox_r3_take_client(app, c, Client::Groups)
}
fn checkbox_r3_hold_group_kind(
    app: &Application,
    c: &Coordinator,
) -> (CollectionCompletion, String) {
    assert!(c.pending.borrow().is_empty());
    let (local, request, proof) = c
        .groups
        .borrow_mut()
        .next_proved()
        .expect("original proved group request");
    let kind = match request {
        g::Request::Click { .. } => "Click",
        g::Request::BeginAll { .. } => "BeginAll",
        _ => "Other",
    }
    .to_string();
    assert!(c.enqueue_proved(
        Client::Groups,
        Route::Groups(local),
        w::Request::GroupsSelection(request),
        proof
    ));
    c.dispatch();
    let held = checkbox_r3_take_group(app, c);
    assert!(held.admission.is_none() && held.result.is_ok());
    (held, kind)
}

#[test]
fn checkbox_r3_root_held_point_catalog_demand_drains_original_page() {
    let (sandbox, db) = fixture(4, false);
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view, c) = open(&app);
    checkbox_r3_settle(&view, &app, &c);
    let a = view.get_group_values().row_data(0).unwrap();
    let b = view.get_group_values().row_data(1).unwrap();
    let catalog = c.fields.catalog.get();
    view.invoke_group_checked(a.token, true, view.get_group_check_display());
    let held = checkbox_r3_hold_group(&app, &c);
    view.invoke_group_checked(b.token, true, view.get_group_check_display());
    let immediate = view.get_group_values().row_data(1).unwrap().checked;
    c.request_current_group_checks_page(&view);
    let excluded = c.fields.catalog.get() == catalog
        && !c.fields.catalog_wanted.get()
        && c.groups.borrow().selection_pending();
    c.completion(&view, held);
    checkbox_r3_settle(&view, &app, &c);
    let count = c.groups.borrow().checked();
    close(view, app, c);
    assert!(immediate && excluded);
    assert_eq!(count, 2);
}

#[test]
fn checkbox_r3_root_catalog_worker_replaced_before_reply_rejects_old_page() {
    let (sandbox, db) = fixture(4, false);
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view, c) = open(&app);
    checkbox_r3_settle(&view, &app, &c);
    let row = view.get_group_values().row_data(0).unwrap();
    let old_display = view.get_group_check_display();
    c.request_current_group_checks_page(&view);
    let stamp = c.fields.catalog.get().unwrap();
    c.fields.catalog_wanted.set(false);
    assert!(c.enqueue_proved(
        Client::Catalog,
        Route::FieldCatalog(stamp),
        w::Request::FieldGroups {
            field: stamp.field,
            registry: stamp.registry,
            after: None,
        },
        c.fields.catalog_proof.get()
    ));
    c.dispatch();
    let held = checkbox_r3_take_client(&app, &c, Client::Catalog);
    assert!(held.admission.is_none() && held.result.is_ok());
    view.invoke_group_checked(row.token, true, old_display);
    let refused = !c.groups.borrow().selection_pending()
        && c.groups.borrow().checked() == 0
        && !view.get_group_selection_ready();
    c.completion(&view, held);
    checkbox_r3_settle(&view, &app, &c);
    let count = c.groups.borrow().checked();
    close(view, app, c);
    assert!(refused);
    assert_eq!(count, 0);
}

#[test]
fn checkbox_r3_root_catalog_missing_snapshot_retains_original_completion() {
    let (sandbox, db) = fixture(4, false);
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view, c) = open(&app);
    checkbox_r3_settle(&view, &app, &c);
    c.request_current_group_checks_page(&view);
    let stamp = c.fields.catalog.get().unwrap();
    c.fields.catalog_wanted.set(false);
    assert!(c.enqueue_proved(
        Client::Catalog,
        Route::FieldCatalog(stamp),
        w::Request::FieldGroups {
            field: stamp.field,
            registry: stamp.registry,
            after: None
        },
        c.fields.catalog_proof.get()
    ));
    c.dispatch();
    let held = checkbox_r3_take_client(&app, &c, Client::Catalog);
    let ticket = held.local_ticket;
    let errors = c.error_serial.get();
    c.completion_snapshot(&view, held, None);
    let owned = c
        .catalog_completion
        .borrow()
        .as_ref()
        .is_some_and(|r| r.local_ticket == ticket)
        && c.pending
            .borrow()
            .iter()
            .any(|r| r.client == Client::Catalog && r.local == ticket);
    checkbox_r3_settle(&view, &app, &c);
    let released = c.catalog_completion.borrow().is_none();
    let no_false_error = c.error_serial.get() == errors;
    close(view, app, c);
    assert!(
        owned && released && no_false_error,
        "snapshot contention must retain and consume the exact original reply"
    );
}

#[test]
fn checkbox_r3_root_accepted_open_ack_retires_before_fresh_demand() {
    let (sandbox, db) = fixture(4, false);
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view, c) = open(&app);
    checkbox_r3_settle(&view, &app, &c);
    view.invoke_group_field("3".into(), view.get_group_scope(), view.get_group_display());
    // Advance cleanup only, without creating/hydrating another scope yet.
    loop {
        let next = c.groups.borrow_mut().next_proved();
        let Some((local, request, proof)) = next else {
            break;
        };
        assert!(matches!(
            request,
            g::Request::RetireScope(_) | g::Request::Reclaim
        ));
        assert!(c.enqueue_proved(
            Client::Groups,
            Route::Groups(local),
            w::Request::GroupsSelection(request),
            proof
        ));
        c.dispatch();
        c.completion(&view, checkbox_r3_take_group(&app, &c));
    }
    let mut snapshot = None;
    until(|| {
        snapshot = app.snapshot().filter(|s| s.fields.actions_current());
        snapshot.is_some()
    });
    let snapshot = snapshot.unwrap();
    c.observe_fields(&view, &snapshot);
    c.observe_group_checks(&view, &snapshot);
    let (held, kind) = checkbox_r3_hold_group_kind(&app, &c);
    assert_eq!(kind, "Other");
    let acquired = match held.result.as_ref().unwrap() {
        Payload::Dynamic(reply) => match reply.result().unwrap() {
            w::Response::GroupsSelection(g::Response::Scope(token)) => *token,
            _ => panic!(),
        },
        _ => panic!(),
    };
    let baseline = snapshot.metadata.saved.registry().unwrap();
    let proof = snapshot.fields.action_proof().unwrap();
    let request = app.allocate_settings_request().unwrap();
    app.try_save_fields_with_proof(baseline.clone(), baseline, request, proof)
        .unwrap();
    let mut current = None;
    until(|| {
        current = app
            .snapshot()
            .filter(|s| s.fields.actions_current() && s.fields.action_proof() != Some(proof));
        current.is_some()
    });
    let current = current.unwrap();
    c.observe_fields(&view, &current);
    c.observe_group_checks(&view, &current);
    c.completion(&view, held);
    checkbox_r3_settle(&view, &app, &c);
    let final_scope = c.groups.borrow().scope().unwrap();
    let checks = c.groups.borrow().checked();
    close(view, app, c);
    assert_ne!(
        final_scope, acquired,
        "accepted obsolete Open must retire its original token before replacement"
    );
    assert_eq!(checks, 0);
}

#[test]
fn checkbox_r3_root_rejected_read_waits_but_new_visit_reuses_current_proof() {
    let (sandbox, db) = fixture(4, false);
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view, c) = open(&app);
    checkbox_r3_settle(&view, &app, &c);
    view.invoke_group_field("3".into(), view.get_group_scope(), view.get_group_display());
    loop {
        let Some((local, request, proof)) = c.groups.borrow_mut().next_proved() else {
            break;
        };
        assert!(matches!(
            request,
            g::Request::RetireScope(_) | g::Request::Reclaim
        ));
        assert!(c.enqueue_proved(
            Client::Groups,
            Route::Groups(local),
            w::Request::GroupsSelection(request),
            proof
        ));
        c.dispatch();
        c.completion(&view, checkbox_r3_take_group(&app, &c));
    }
    let mut snapshot = None;
    until(|| {
        snapshot = app.snapshot().filter(|s| s.fields.actions_current());
        snapshot.is_some()
    });
    let snapshot = snapshot.unwrap();
    let proof = snapshot.fields.action_proof();
    c.observe_fields(&view, &snapshot);
    c.observe_group_checks(&view, &snapshot);
    let (local, request, event_proof) = c.groups.borrow_mut().next_proved().unwrap();
    assert!(matches!(request, g::Request::OpenScope { .. }));
    assert_eq!(event_proof, proof);
    // Controlled known nonadmission: this exact request has never entered
    // Application/SQL. Exercise its terminal UI disposition, not fake commit.
    c.groups.borrow_mut().not_admitted(local);
    drop(request);
    for _ in 0..8 {
        c.observe_group_checks(&view, &snapshot);
        assert!(c.groups.borrow_mut().next_proved().is_none());
    }
    view.invoke_navigate(2);
    view.invoke_group_field("3".into(), view.get_group_scope(), view.get_group_display());
    checkbox_r3_settle(&view, &app, &c);
    let field = c.groups.borrow().scope().unwrap().field;
    let mut current = None;
    until(|| {
        current = app.snapshot();
        current.is_some()
    });
    let same_proof = current.unwrap().fields.action_proof() == proof;
    close(view, app, c);
    assert_eq!(field, crate::library_fields::FieldId::ALBUM);
    assert!(same_proof);
}

#[test]
fn checkbox_r3_root_group_and_track_all_parity_with_point_override() {
    let (sandbox, db) = fixture(4, false);
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view, c) = open(&app);
    checkbox_r3_settle(&view, &app, &c);
    view.invoke_group_all(true, view.get_group_check_display());
    view.invoke_group_all(false, view.get_group_check_display());
    let row = view.get_group_values().row_data(0).unwrap();
    view.invoke_group_checked(row.token, true, view.get_group_check_display());
    let immediate = view.get_group_values().row_data(0).unwrap().checked;
    checkbox_r3_settle(&view, &app, &c);
    let group_count = c.groups.borrow().checked();
    checkbox_r3_songs(&view, &app, &c);
    for _ in 0..2 {
        let p = crate::ui::SongPress {
            valid: true,
            identity: "".into(),
            scope: view.get_table_scope(),
            display: view.get_table_display(),
            capture: format!(
                "h:all:{}",
                if view.get_table_selection_partial() {
                    "1"
                } else {
                    "0"
                }
            )
            .into(),
            index: -1,
            checked: view.get_table_all_checked(),
            shift: false,
            action: 10,
        };
        let accepted = view.invoke_table_press_validate(p);
        assert!(accepted.valid);
        view.invoke_table_intent(accepted, 0.0, 0.0);
    }
    checkbox_r3_track_toggle(&view, &c, 0, false);
    let unavailable = !view.get_table_has_checked();
    until(|| {
        pump(&view, &app, &c);
        c.table.summary_current.get() && !c.table.unsettled() && c.pending.borrow().is_empty()
    });
    let track_count = c.checked.get();
    close(view, app, c);
    assert!(immediate && unavailable);
    assert_eq!(group_count, 1);
    assert_eq!(track_count, 1);
}

#[test]
fn checkbox_r3_root_queued_original_proof_rejects_after_actual_save_ack() {
    let (sandbox, db) = fixture(4, false);
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view, c) = open(&app);
    checkbox_r3_settle(&view, &app, &c);
    let a = view.get_group_values().row_data(0).unwrap();
    let b = view.get_group_values().row_data(1).unwrap();
    view.invoke_group_checked(a.token, true, view.get_group_check_display());
    let held = checkbox_r3_hold_group(&app, &c);
    view.invoke_group_checked(b.token, true, view.get_group_check_display());
    let old_scope = c.groups.borrow().scope();
    let mut saved_snapshot = None;
    until(|| {
        saved_snapshot = app.snapshot().filter(|s| s.fields.actions_current());
        saved_snapshot.is_some()
    });
    let snapshot = saved_snapshot.unwrap();
    let proof = snapshot.fields.action_proof().unwrap();
    let baseline = snapshot.metadata.saved.registry().unwrap();
    let registry_stamp = snapshot.fields.stamp;
    let mut candidate = baseline.clone();
    candidate.roles.same_folder_lyrics = !candidate.roles.same_folder_lyrics;
    let request = app.allocate_settings_request().unwrap();
    app.try_save_fields_with_proof(baseline, candidate, request, proof)
        .unwrap();
    assert!(app.snapshot().is_none_or(|s| !s.fields.actions_current()));
    until(|| {
        app.snapshot()
            .is_some_and(|s| s.fields.actions_current() && s.fields.action_proof() != Some(proof))
    });
    let mut acknowledged = None;
    until(|| {
        acknowledged = app.snapshot().filter(|s| s.fields.actions_current());
        acknowledged.is_some()
    });
    let stable_registry_stamp = acknowledged.unwrap().fields.stamp == registry_stamp;
    c.completion(&view, held);
    let (local, request, original_proof) = c.groups.borrow_mut().next_proved().unwrap();
    assert!(matches!(request, g::Request::Click { .. }));
    let retained = original_proof == Some(proof);
    assert!(c.enqueue_proved(
        Client::Groups,
        Route::Groups(local),
        w::Request::GroupsSelection(request),
        original_proof
    ));
    c.dispatch();
    checkbox_r3_settle(&view, &app, &c);
    let final_scope = c.groups.borrow().scope();
    let count = c.groups.borrow().checked();
    let feedback = c.error_message();
    close(view, app, c);
    assert!(retained, "queued B's event-time proof must never refresh");
    assert!(
        stable_registry_stamp,
        "role-policy-only ACK must retain the collection stamp"
    );
    assert_ne!(final_scope, old_scope);
    assert_eq!(count, 0, "stale B rejects; a fresh view scope starts empty");
    assert!(
        feedback.is_some(),
        "known stale gesture refusal must be explicit"
    );
}

#[test]
fn checkbox_r3_root_navigation_drains_b_then_all_on_original_scope() {
    let (sandbox, db) = fixture(4, false);
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view, c) = open(&app);
    checkbox_r3_settle(&view, &app, &c);
    let a = view.get_group_values().row_data(0).unwrap();
    let b = view.get_group_values().row_data(1).unwrap();
    let old_scope = c.groups.borrow().scope();
    view.invoke_group_checked(a.token, true, view.get_group_check_display());
    let held = checkbox_r3_hold_group(&app, &c);
    view.invoke_group_checked(b.token, true, view.get_group_check_display());
    view.invoke_group_all(true, view.get_group_check_display());
    view.invoke_group_field("3".into(), view.get_group_scope(), view.get_group_display());
    assert!(c.groups.borrow().document_renewal_target().is_none());
    c.completion(&view, held);
    let (b_reply, b_phase) = checkbox_r3_hold_group_kind(&app, &c);
    c.completion(&view, b_reply);
    let (all_reply, all_phase) = checkbox_r3_hold_group_kind(&app, &c);
    let all_scope = match all_reply.result.as_ref().unwrap() {
        Payload::Dynamic(reply) => match reply.result().unwrap() {
            w::Response::GroupsSelection(g::Response::All { token, .. }) => Some(*token),
            _ => None,
        },
        _ => None,
    };
    c.completion(&view, all_reply);
    checkbox_r3_settle(&view, &app, &c);
    let final_scope = c.groups.borrow().scope();
    let count = c.groups.borrow().checked();
    close(view, app, c);
    assert_eq!(b_phase, "Click");
    assert_eq!(all_phase, "BeginAll");
    assert_eq!(all_scope, old_scope);
    assert_ne!(final_scope, old_scope);
    assert_eq!(count, 0);
}

#[test]
fn checkbox_r3_root_close_discards_b_and_all_keeps_held_a() {
    let (sandbox, db) = fixture(4, false);
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view, c) = open(&app);
    checkbox_r3_settle(&view, &app, &c);
    let a = view.get_group_values().row_data(0).unwrap();
    let b = view.get_group_values().row_data(1).unwrap();
    view.invoke_group_checked(a.token, true, view.get_group_check_display());
    let held = checkbox_r3_hold_group(&app, &c);
    view.invoke_group_checked(b.token, true, view.get_group_check_display());
    view.invoke_group_all(true, view.get_group_check_display());
    let queued = c.groups.borrow().selection_pending();
    view.set_closing(true);
    c.begin_close(&view);
    let discarded = !c.groups.borrow().selection_pending();
    let blocked = !c.close_ready();
    c.completion(&view, held);
    close(view, app, c);
    assert!(queued);
    assert!(discarded && blocked);
}

#[test]
fn checkbox_r3_root_same_row_two_intents_before_any_completion() {
    let (sandbox, db) = fixture(4, false);
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view, c) = open(&app);
    checkbox_r3_settle(&view, &app, &c);
    let original = view.get_group_values().row_data(0).unwrap();
    assert!(original.check_known && !original.check_pending && !original.checked);
    let selected = checkbox_r3_snapshot(&app).selected;

    // No pump/timer update/completion consumption between these callbacks.
    // Observe owner-fed projection before any SQL result could be delivered.
    view.invoke_group_checked(original.token.clone(), true, view.get_group_check_display());
    let first = view.get_group_values().row_data(0).unwrap();
    let first_input_ready =
        view.get_group_selection_ready() && first.check_known && !first.check_pending;
    view.invoke_group_checked(original.token, false, view.get_group_check_display());
    let second = view.get_group_values().row_data(0).unwrap();
    let second_input_ready =
        view.get_group_selection_ready() && second.check_known && !second.check_pending;
    checkbox_r3_settle(&view, &app, &c);
    let settled = view.get_group_values().row_data(0).unwrap();
    let authoritative_count = c.groups.borrow().checked();
    let selected_after = checkbox_r3_snapshot(&app).selected;
    // Finish original ownership before assertions on observed failure evidence.
    close(view, app, c);

    assert!(first.checked, "first intent must project immediately");
    assert!(
        first_input_ready,
        "pending point write must permit the next point intent"
    );
    assert!(
        !second.checked,
        "second intent must project the inverse immediately"
    );
    assert!(
        second_input_ready,
        "second pending point write must remain interactive"
    );
    assert!(
        !settled.checked,
        "late first ACK must not overwrite final parity"
    );
    assert_eq!(authoritative_count, 0);
    assert_eq!(
        selected_after, selected,
        "checks must not select/play a row"
    );
}

#[test]
fn checkbox_r3_root_distinct_row_intents_before_any_completion() {
    let (sandbox, db) = fixture(4, false);
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view, c) = open(&app);
    checkbox_r3_settle(&view, &app, &c);
    let a = view.get_group_values().row_data(0).unwrap();
    let b = view.get_group_values().row_data(1).unwrap();
    assert_ne!(a.token, b.token);
    assert!(a.check_known && b.check_known && !a.checked && !b.checked);
    let selected = checkbox_r3_snapshot(&app).selected;

    view.invoke_group_checked(a.token, true, view.get_group_check_display());
    let a_immediate = view.get_group_values().row_data(0).unwrap().checked;
    view.invoke_group_checked(b.token, true, view.get_group_check_display());
    let b_immediate = view.get_group_values().row_data(1).unwrap().checked;
    checkbox_r3_settle(&view, &app, &c);
    let a_settled = view.get_group_values().row_data(0).unwrap().checked;
    let b_settled = view.get_group_values().row_data(1).unwrap().checked;
    let authoritative_count = c.groups.borrow().checked();
    let selected_after = checkbox_r3_snapshot(&app).selected;
    close(view, app, c);

    assert!(
        a_immediate && b_immediate,
        "each accepted row intent must project immediately"
    );
    assert!(
        a_settled && b_settled,
        "both stable IDs must reach authoritative selection"
    );
    assert_eq!(authoritative_count, 2);
    assert_eq!(selected_after, selected);
}
