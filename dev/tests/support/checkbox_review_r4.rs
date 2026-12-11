// GPL-3.0-only. Appended to the frozen actual-root group fixture module.
// Geometry-only Slint outputs in that snapshot measure production delegates;
// pointer tests invoke neither checkbox callbacks nor forged press receipts.

fn checkbox_r4_take(
    app: &Application,
    c: &Coordinator,
    view: &MainWindow,
    client: Client,
) -> CollectionCompletion {
    let mut wanted = None;
    until(|| {
        c.stop_continuation();
        // A facade Busy/Full is known nonadmission and leaves this exact
        // request in the original slot. Progress only that retained request;
        // never resubmit an accepted/uncertain owner while holding its reply.
        let unsent = c
            .pending
            .borrow()
            .iter()
            .any(|p| p.client == client && p.request.is_some());
        if unsent {
            c.dispatch();
        }
        if let Some(reply) = app.take_collection_completion() {
            if reply.client == client {
                wanted = Some(reply);
            } else {
                c.completion(view, reply);
            }
        }
        assert!(
            wanted.is_some() || c.pending.borrow().iter().any(|p| p.client == client),
            "Original test reply was consumed or definitively refused: {:?}",
            c.error_message()
        );
        wanted.is_some()
    });
    wanted.unwrap()
}
fn checkbox_r4_group_next(
    view: &MainWindow,
    app: &Application,
    c: &Coordinator,
) -> (String, CollectionCompletion) {
    let (local, request, proof) = c
        .groups
        .borrow_mut()
        .next_proved()
        .expect("original group progress");
    let kind = match request {
        g::Request::Click { .. } => "Click",
        g::Request::BeginAll { .. } => "BeginAll",
        g::Request::RetireScope(_) => "RetireScope",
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
    (kind, checkbox_r4_take(app, c, view, Client::Groups))
}
fn checkbox_r4_table_next(
    view: &MainWindow,
    app: &Application,
    c: &Coordinator,
) -> (String, CollectionCompletion) {
    let (local, request, proof) = c.table.next_proved().expect("original table progress");
    let changed = match request {
        s::Request::Click {
            track,
            checked,
            shift: false,
            ..
        } => Some((track, checked)),
        _ => None,
    };
    let kind = match request {
        s::Request::Click { shift: true, .. } => "Shift",
        s::Request::Click { .. } => "Point",
        _ => "Other",
    }
    .to_string();
    assert!(c.enqueue_proved(
        Client::Table,
        Route::Table(local, changed),
        w::Request::Selection(request),
        proof
    ));
    c.dispatch();
    (kind, checkbox_r4_take(app, c, view, Client::Table))
}
fn checkbox_r4_cold_read(
    view: &MainWindow,
    app: &Application,
    c: &Coordinator,
    slot: usize,
) -> CollectionCompletion {
    let row = c.table.visible.borrow()[slot];
    c.table.visible.borrow_mut()[slot].checked = None;
    let mut cell = c.table.cells.row_data(row.index).unwrap();
    cell.ready = false;
    c.table
        .cells
        .publish(c.table.incarnation.get(), row.index, row.track, cell);
    let scope = c.table.live.get().unwrap();
    // Same production original Display lane and InspectPoint operation used
    // for a newly realized cold row. The reply is real SQL, held as sole owner.
    assert!(c.enqueue(
        Client::Display,
        Route::Point(scope, row.track),
        w::Request::Selection(s::Request::InspectPoint {
            token: scope.token,
            track: row.track
        })
    ));
    c.dispatch();
    checkbox_r4_take(app, c, view, Client::Display)
}
fn checkbox_r4_settle_tracks(view: &MainWindow, app: &Application, c: &Coordinator) {
    let started = Instant::now();
    let mut reported = false;
    until(|| {
        pump(view, app, c);
        if !reported && started.elapsed() > Duration::from_secs(8) {
            reported = true;
            eprintln!(
                "R4 settle diagnostics: {} summary_dirty={} checked={} rows={:?} pending={:?} error={:?}",
                c.table.checkbox_r4_state(),
                c.summary_dirty.get(),
                c.checked.get(),
                c.table
                    .visible
                    .borrow()
                    .iter()
                    .map(|r| (r.index, r.track, r.checked))
                    .collect::<Vec<_>>(),
                c.pending
                    .borrow()
                    .iter()
                    .map(|r| (r.client, r.local, r.route, r.request.is_some()))
                    .collect::<Vec<_>>(),
                c.error_message()
            );
        }
        c.table.summary_current.get() && !c.table.unsettled() && c.pending.borrow().is_empty()
    });
    c.stop_continuation();
}

#[test]
fn checkbox_r4_away_present_preserves_original_b_all_drain() {
    let (sandbox, db) = fixture(4, false);
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view, c) = open(&app);
    checkbox_r3_settle(&view, &app, &c);
    let original = c.groups.borrow().scope();
    let a = view.get_group_values().row_data(0).unwrap();
    let b = view.get_group_values().row_data(1).unwrap();
    view.invoke_group_checked(a.token, true, view.get_group_check_display());
    let (_, held_a) = checkbox_r4_group_next(&view, &app, &c);
    view.invoke_group_checked(b.token, true, view.get_group_check_display());
    view.invoke_group_all(true, view.get_group_check_display());
    view.invoke_navigate(2);
    for _ in 0..4 {
        pump(&view, &app, &c);
        c.stop_continuation();
        assert!(c.groups.borrow().document_renewal_target().is_none());
        assert!(c.fields.catalog.get().is_none());
        assert!(!view.get_group_selection_ready());
    }
    c.completion(&view, held_a);
    let (b_kind, b_reply) = checkbox_r4_group_next(&view, &app, &c);
    c.completion(&view, b_reply);
    let (all_kind, all_reply) = checkbox_r4_group_next(&view, &app, &c);
    let all_scope = match all_reply.result.as_ref().unwrap() {
        Payload::Dynamic(r) => match r.result().unwrap() {
            w::Response::GroupsSelection(g::Response::All { token, .. }) => Some(*token),
            _ => None,
        },
        _ => None,
    };
    c.completion(&view, all_reply);
    until(|| {
        pump(&view, &app, &c);
        c.groups.borrow().close_ready()
    });
    c.stop_continuation();
    view.invoke_group_field("2".into(), view.get_group_scope(), view.get_group_display());
    checkbox_r3_settle(&view, &app, &c);
    let fresh = c.groups.borrow().scope();
    let count = c.groups.borrow().checked();
    close(view, app, c);
    assert_eq!(
        b_kind, "Click",
        "ordinary away presentation must not discard admitted B"
    );
    assert_eq!(all_kind, "BeginAll");
    assert_eq!(all_scope, original);
    assert_ne!(fresh, original);
    assert_eq!(count, 0);
}

#[test]
fn checkbox_r4_registry_change_keeps_b_until_explicit_original_proof_refusal() {
    let (sandbox, db) = fixture(4, false);
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view, c) = open(&app);
    checkbox_r3_settle(&view, &app, &c);
    let original = c.groups.borrow().scope();
    let a = view.get_group_values().row_data(0).unwrap();
    let b = view.get_group_values().row_data(1).unwrap();
    view.invoke_group_checked(a.token, true, view.get_group_check_display());
    let (_, held_a) = checkbox_r4_group_next(&view, &app, &c);
    view.invoke_group_checked(b.token, true, view.get_group_check_display());
    view.invoke_group_all(true, view.get_group_check_display());
    let snapshot = checkbox_r3_snapshot(&app);
    let proof = snapshot.fields.action_proof().unwrap();
    let baseline = snapshot.metadata.saved.registry().unwrap();
    let mut candidate = baseline.clone();
    candidate
        .fields
        .iter_mut()
        .find(|f| f.id == crate::library_fields::FieldId::ARTIST)
        .unwrap()
        .name = "Renamed Artist".into();
    let request = app.allocate_settings_request().unwrap();
    app.try_save_fields_with_proof(candidate, baseline, request, proof)
        .unwrap();
    let mut current = None;
    until(|| {
        current = app
            .snapshot()
            .filter(|s| s.fields.actions_current() && s.fields.action_proof() != Some(proof));
        current.is_some()
    });
    let current = current.unwrap();
    assert_ne!(current.fields.stamp, snapshot.fields.stamp);
    c.observe_fields(&view, &current);
    c.observe_group_checks(&view, &current);
    let retained = c.groups.borrow().selection_pending();
    c.completion(&view, held_a);
    let (local, request, original_proof) = c.groups.borrow_mut().next_proved().unwrap();
    let b = matches!(request, g::Request::Click { .. });
    assert!(c.enqueue_proved(
        Client::Groups,
        Route::Groups(local),
        w::Request::GroupsSelection(request),
        original_proof
    ));
    c.dispatch();
    checkbox_r3_settle(&view, &app, &c);
    let count = c.groups.borrow().checked();
    let fresh = c.groups.borrow().scope();
    let feedback = c.error_message();
    close(view, app, c);
    assert!(retained && b);
    assert_eq!(original_proof, Some(proof));
    assert!(feedback.is_some());
    assert_eq!(count, 0);
    assert_ne!(fresh, original);
}

#[test]
fn checkbox_r4_actual_point_read_cannot_overwrite_active_shift_or_parity() {
    let (sandbox, db) = fixture(4, false);
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view, c) = open(&app);
    checkbox_r3_settle(&view, &app, &c);
    checkbox_r3_songs(&view, &app, &c);
    checkbox_r3_track_toggle(&view, &c, 0, false);
    checkbox_r4_settle_tracks(&view, &app, &c);
    let held_read = checkbox_r4_cold_read(&view, &app, &c, 1);
    checkbox_r3_track_toggle(&view, &c, 2, true);
    let (kind, held_range) = checkbox_r4_table_next(&view, &app, &c);
    assert_eq!(kind, "Shift");
    let cold = c.table.visible.borrow()[1].track;
    c.table.publish_check(&view, cold, false);
    let active_resolver = c.table.visible.borrow()[1].checked;
    c.completion(&view, held_read);
    let protected = c.table.visible.borrow()[1].checked;
    checkbox_r3_track_toggle(&view, &c, 1, false);
    c.table.publish_check(&view, cold, true);
    let queued_resolver = c.table.visible.borrow()[1].checked;
    c.completion(&view, held_range);
    checkbox_r4_settle_tracks(&view, &app, &c);
    let count = c.checked.get();
    let bit = c.table.visible.borrow()[1].checked;
    close(view, app, c);
    assert_eq!(active_resolver, Some(true));
    assert_eq!(queued_resolver, Some(false));
    assert_eq!(
        protected,
        Some(true),
        "old SQL Point must fall behind the active range overlay"
    );
    assert_eq!(bit, Some(false));
    assert_eq!(count, 2);
}

#[test]
fn checkbox_r4_point_after_all_barrier_rejects_older_read_after_ack() {
    let (sandbox, db) = fixture(4, false);
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view, c) = open(&app);
    checkbox_r3_settle(&view, &app, &c);
    checkbox_r3_songs(&view, &app, &c);
    let held_read = checkbox_r4_cold_read(&view, &app, &c, 1);
    c.table.select_all(&view, false).unwrap();
    checkbox_r3_track_toggle(&view, &c, 1, false);
    let held_point = loop {
        let (kind, reply) = checkbox_r4_table_next(&view, &app, &c);
        if kind == "Point" {
            break reply;
        }
        c.completion(&view, reply);
    };
    // Even after the write's original ACK, the older read cannot become a new
    // acknowledged value. This is the neighboring end of the active interval.
    c.completion(&view, held_point);
    c.completion(&view, held_read);
    let protected = c.table.visible.borrow()[1].checked;
    checkbox_r3_track_toggle(&view, &c, 1, false);
    checkbox_r4_settle_tracks(&view, &app, &c);
    let count = c.checked.get();
    close(view, app, c);
    assert_eq!(protected, Some(true));
    assert_eq!(
        count, 0,
        "the next admitted gesture must invert intended/acknowledged true"
    );
}

fn checkbox_r4_render(view: &MainWindow) {
    slint::platform::update_timers_and_animations();
    let _ = view.window().take_snapshot().unwrap();
}
fn checkbox_r4_pointer(view: &MainWindow, x: f32, y: f32, down: bool) {
    use slint::platform::{PointerEventButton, WindowEvent};
    let position = slint::LogicalPosition::new(x, y);
    view.window()
        .dispatch_event(WindowEvent::PointerMoved { position });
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
}
fn checkbox_r4_click(view: &MainWindow, x: f32, y: f32) {
    checkbox_r4_pointer(view, x, y, true);
    checkbox_r4_pointer(view, x, y, false);
}
fn checkbox_r4_show(view: &MainWindow, c: &Coordinator) {
    view.set_motion_speed_index(3);
    view.window().set_size(slint::PhysicalSize::new(1250, 875));
    view.show().unwrap();
    view.window()
        .dispatch_event(slint::platform::WindowEvent::WindowActiveChanged(true));
    checkbox_r4_render(view);
    c.stop_continuation();
}

#[test]
fn checkbox_r4_full_group_pointer_bursts_all_and_held_unrelated_ack() {
    let (sandbox, db) = fixture(4, false);
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view, c) = open(&app);
    checkbox_r3_settle(&view, &app, &c);
    checkbox_r4_show(&view, &c);
    let r = view.get_checkbox_test_group_first();
    let step = view.get_checkbox_test_group_step();
    let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
    assert!(r.width > 0.0 && step > 0.0);
    checkbox_r4_click(&view, x, y);
    checkbox_r4_click(&view, x, y);
    checkbox_r4_click(&view, x, y + step);
    let parity = view.get_group_values().row_data(0).unwrap().checked;
    let different = view.get_group_values().row_data(1).unwrap().checked;
    checkbox_r3_settle(&view, &app, &c);
    checkbox_r4_render(&view);
    let r = view.get_checkbox_test_group_first();
    let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
    checkbox_r4_click(&view, x, y);
    let (_, held) = checkbox_r4_group_next(&view, &app, &c);
    checkbox_r4_pointer(&view, x, y + step, true);
    c.completion(&view, held);
    c.project_group_check_state(&view);
    checkbox_r4_pointer(&view, x, y + step, false);
    let held_inverse = view.get_group_values().row_data(1).unwrap().checked;
    checkbox_r3_settle(&view, &app, &c);
    checkbox_r4_render(&view);
    let h = view.get_checkbox_test_group_all();
    checkbox_r4_click(&view, h.x + h.width / 2.0, h.y + h.height / 2.0);
    checkbox_r4_click(&view, h.x + h.width / 2.0, h.y + h.height / 2.0);
    checkbox_r3_settle(&view, &app, &c);
    let count = c.groups.borrow().checked();
    let section = view.get_section();
    let selected = checkbox_r3_snapshot(&app).selected;
    close(view, app, c);
    assert!(
        !parity && different && !held_inverse,
        "full production delegates must feed every admitted pointer gesture to their queue"
    );
    assert_eq!(count, 0);
    assert_eq!(section, 5);
    assert!(selected.is_none());
}

#[test]
fn checkbox_r4_full_songtable_pointer_parity_shift_all_and_held_ack() {
    let (sandbox, db) = fixture(4, true);
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view, c) = open(&app);
    checkbox_r3_settle(&view, &app, &c);
    checkbox_r3_songs(&view, &app, &c);
    checkbox_r4_show(&view, &c);
    let h = view.get_song_row_height();
    let x = view.get_song_viewport_x() + view.get_song_scroll_x() + h / 2.0;
    let y = view.get_song_viewport_y() + view.get_song_scroll_y() + h / 2.0;
    checkbox_r4_click(&view, x, y);
    checkbox_r4_click(&view, x, y);
    checkbox_r4_click(&view, x, y + h);
    let parity = c.table.visible.borrow()[0].checked;
    let different = c.table.visible.borrow()[1].checked;
    checkbox_r4_settle_tracks(&view, &app, &c);
    checkbox_r4_render(&view);
    let a = c.table.visible.borrow()[0].track;
    checkbox_r4_click(&view, x, y);
    let (local, request, proof) = c.table.next_proved().unwrap();
    assert!(c.enqueue_proved(
        Client::Table,
        Route::Table(local, Some((a, true))),
        w::Request::Selection(request),
        proof
    ));
    c.dispatch();
    let held = checkbox_r4_take(&app, &c, &view, Client::Table);
    checkbox_r4_pointer(&view, x, y + h, true);
    c.completion(&view, held);
    c.publish_selection_state(&view, &checkbox_r3_snapshot(&app));
    checkbox_r4_pointer(&view, x, y + h, false);
    let inverse = c.table.visible.borrow()[1].checked;
    checkbox_r4_settle_tracks(&view, &app, &c);
    checkbox_r4_render(&view);
    // A final explicit click leaves row0 as Shift anchor, then real modifier
    // pointer input checks its inclusive range through the production table.
    checkbox_r4_click(&view, x, y);
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed {
            text: slint::platform::Key::Shift.into(),
        });
    checkbox_r4_click(&view, x, y + 2.0 * h);
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyReleased {
            text: slint::platform::Key::Shift.into(),
        });
    checkbox_r4_settle_tracks(&view, &app, &c);
    let range_count = c.checked.get();
    checkbox_r4_render(&view);
    let hy = view.get_song_viewport_y() - h / 2.0;
    checkbox_r4_click(&view, x, hy);
    checkbox_r4_click(&view, x, hy);
    checkbox_r4_settle_tracks(&view, &app, &c);
    let count = c.checked.get();
    let selected = checkbox_r3_snapshot(&app).selected;
    let section = view.get_section();
    close(view, app, c);
    assert_eq!(parity, Some(false));
    assert_eq!(different, Some(true));
    assert_eq!(inverse, Some(false));
    assert_eq!(range_count, 3);
    assert_eq!(count, 0);
    assert!(selected.is_none());
    assert_eq!(section, 0);
}
