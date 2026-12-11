// GPL-3.0-only. Actual-root currency race and bounded readiness publication.
fn improvement_import_one(
    app: &Application,
    sandbox: &crate::test_support::Sandbox,
    revision: u64,
) -> ApplicationSnapshot {
    let music = crate::import::tests::music(sandbox);
    crate::import::tests::recovery_long_wave(&music.join("owned-currency-race.wav"));
    until(
        || match app.try_command(crate::application::Command::Import(music.clone())) {
            Ok(()) => true,
            Err(crate::application::CommandAdmission::Busy) => false,
            result => panic!("Unexpected exact import admission: {result:?}"),
        },
    );
    let mut current = None;
    until(|| {
        current = app.snapshot().filter(|s| {
            s.database_generation > revision
                && s.import.finished()
                && s.import.retired
                && s.fields.ready()
        });
        current.is_some()
    });
    current.unwrap()
}
fn improvement_hold_request(
    view: &MainWindow,
    app: &Application,
    c: &Coordinator,
) -> (bool, CollectionCompletion) {
    let (local, request, entry) = c
        .groups
        .borrow_mut()
        .next_proved()
        .expect("original scope progress");
    let summary = matches!(request, g::Request::Summary(_));
    let proof = if matches!(
        request,
        g::Request::OpenScope { .. } | g::Request::Click { .. } | g::Request::BeginAll { .. }
    ) {
        entry
    } else {
        c.fields.group_operation_proof.get()
    };
    assert!(c.enqueue_proved(
        Client::Groups,
        Route::Groups(local),
        w::Request::GroupsSelection(request),
        proof
    ));
    c.dispatch();
    (summary, checkbox_r4_take(app, c, view, Client::Groups))
}
fn improvement_hold_catalog(
    view: &MainWindow,
    app: &Application,
    c: &Coordinator,
) -> CollectionCompletion {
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
    let reply = checkbox_r4_take(app, c, view, Client::Catalog);
    let problem = match &reply.result {
        Ok(Payload::Dynamic(d)) => format!("dynamic error={:?}", d.result().err()),
        Ok(_) => "unexpected nondynamic payload".to_owned(),
        Err(error) => error.to_string(),
    };
    assert!(
        matches!(&reply.result, Ok(Payload::Dynamic(d)) if matches!(d.result(), Ok(w::Response::Groups(_)))),
        "Original catalog admission={:?}; {problem}; stamp={stamp:?}; field proof={:?}",
        reply.admission,
        c.fields.catalog_proof.get()
    );
    reply
}

#[test]
fn improvement_i1_actual_import_disposes_stale_success_behind_original_group_work() {
    let (sandbox, db) = fixture(4, false);
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view, c) = open(&app);
    renewal_settle(&view, &app, &c);
    renewal_field(&view, "3");
    // Drain only the real original scope retirement. Do not hydrate replacement
    // work until both its wanted scope and catalog can capture revision R.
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
        c.completion(&view, checkbox_r4_take(&app, &c, &view, Client::Groups));
    }
    let before = checkbox_r3_snapshot(&app);
    c.observe_fields(&view, &before);
    c.observe_group_checks(&view, &before);
    let stamp = c.fields.catalog.get().unwrap();
    let (group_local, group_request, group_proof) = loop {
        let (local, request, entry) = c.groups.borrow_mut().next_proved().unwrap();
        let proof = if matches!(request, g::Request::OpenScope { .. }) {
            entry
        } else {
            c.fields.group_operation_proof.get()
        };
        if matches!(request, g::Request::Summary(_)) {
            break (local, request, proof);
        }
        assert!(c.enqueue_proved(
            Client::Groups,
            Route::Groups(local),
            w::Request::GroupsSelection(request),
            proof
        ));
        c.dispatch();
        c.completion(&view, checkbox_r4_take(&app, &c, &view, Client::Groups));
    };
    let catalog = improvement_hold_catalog(&view, &app, &c);
    let catalog_ticket = catalog.local_ticket;
    // One original worker Reply reservation: retain the real Summary request
    // behind the Catalog reply, without holding two completed replies at once.
    assert!(c.enqueue_proved(
        Client::Groups,
        Route::Groups(group_local),
        w::Request::GroupsSelection(group_request),
        group_proof
    ));
    let group_ticket = c.serials.get()[Client::Groups as usize];
    let current = improvement_import_one(&app, &sandbox, stamp.database_revision);
    assert_eq!(current.fields.stamp, Some(stamp.registry));
    c.observe_fields(&view, &current);
    assert!(c.groups.borrow().catalog_deferred());
    assert_eq!(c.fields.catalog.get(), Some(stamp));
    c.present(&view, &current);
    c.stop_continuation();
    assert_eq!(c.fields.catalog.get(), Some(stamp));
    assert!(view.get_group_loading());
    let rows = view.get_group_values();
    c.completion_snapshot(&view, catalog, Some(&current));
    assert!(
        !c.pending
            .borrow()
            .iter()
            .any(|p| p.client == Client::Catalog && p.local == catalog_ticket)
    );
    assert!(
        c.pending
            .borrow()
            .iter()
            .any(|p| p.client == Client::Groups && p.local == group_ticket)
    );
    assert!(std::ptr::eq(
        rows.as_any(),
        view.get_group_values().as_any()
    ));
    assert!(
        !view.get_group_loading() && c.fields.catalog.get().is_none(),
        "Completed success rejected by DB currency retained ownerless Loading"
    );
    assert!(!c.fields.catalog_wanted.get());
    drop(rows);
    let group = checkbox_r4_take(&app, &c, &view, Client::Groups);
    assert_eq!(group.local_ticket, group_ticket);
    c.completion(&view, group);
    renewal_settle(&view, &app, &c);
    let fresh = c.fields.catalog.get().unwrap();
    assert!(fresh.request > stamp.request);
    assert_eq!(fresh.database_revision, current.database_generation);
    assert_eq!(
        c.groups.borrow().scope().unwrap().library_revision,
        current.database_generation
    );
    close(view, app, c);
}

#[test]
fn improvement_i1_old_success_preserves_newer_loading_after_actual_import() {
    let (sandbox, db) = fixture(4, false);
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view, c) = open(&app);
    renewal_settle(&view, &app, &c);
    c.request_current_group_checks_page(&view);
    let stamp = c.fields.catalog.get().unwrap();
    let held = improvement_hold_catalog(&view, &app, &c);
    let current = improvement_import_one(&app, &sandbox, stamp.database_revision);
    // No Groups request is pending: the actual current rail observer can mint
    // a new expectation while the one original Catalog client remains held.
    c.observe_fields(&view, &current);
    let fresh = c.fields.catalog.get().unwrap();
    assert!(fresh.request > stamp.request);
    assert_eq!(fresh.database_revision, current.database_generation);
    assert!(view.get_group_loading() && c.fields.catalog_wanted.get());
    let page = c.groups.borrow().renewal_test_page();
    c.completion_snapshot(&view, held, Some(&current));
    assert_eq!(c.fields.catalog.get(), Some(fresh));
    assert!(view.get_group_loading() && c.fields.catalog_wanted.get());
    assert_eq!(c.groups.borrow().renewal_test_page(), page);
    renewal_settle(&view, &app, &c);
    close(view, app, c);
}

#[test]
fn improvement_i3_capacity_shift_disables_each_row_once_and_preserves_fifo() {
    let (sandbox, db) = fixture(4, false);
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view, c) = open(&app);
    renewal_settle(&view, &app, &c);
    checkbox_r3_songs(&view, &app, &c);
    for n in 0..255 {
        checkbox_r3_track_toggle(&view, &c, n % 2, false);
    }
    assert_eq!(c.table.improvement_capacity_state().0, 255);
    let notices = Rc::new(RefCell::new(Vec::new()));
    let output = notices.clone();
    let cells = c.table.cells.clone();
    crate::ui::library_intent::table_cells::improvement_observe(Some(Box::new(move |index| {
        let row = cells.row_data(index).unwrap();
        output.borrow_mut().push((index, row.ready, row.checked));
    })));
    checkbox_r3_track_toggle(&view, &c, 2, true);
    crate::ui::library_intent::table_cells::improvement_observe(None);
    for row in c.table.visible.borrow().iter() {
        assert_eq!(
            notices
                .borrow()
                .iter()
                .filter(|(index, ready, _)| *index == row.index && !ready)
                .count(),
            1,
            "Each realized row needs one final capacity-disable publication"
        );
        assert!(!c.table.cells.row_data(row.index).unwrap().ready);
    }
    let full = c.table.improvement_capacity_state();
    let bits: Vec<_> = c.table.visible.borrow().iter().map(|r| r.checked).collect();
    assert_eq!(full.0, 256);
    assert_eq!(&bits[..3], &[Some(true); 3]);
    let refused = view.invoke_table_press_validate(checkbox_r3_track_intent(&view, &c, 1, false));
    assert!(!refused.valid);
    assert_eq!(c.table.improvement_capacity_state(), full);
    assert_eq!(
        c.table
            .visible
            .borrow()
            .iter()
            .map(|r| r.checked)
            .collect::<Vec<_>>(),
        bits
    );
    let (_, first) = checkbox_r4_table_next(&view, &app, &c);
    assert!(c.table.input_ready());
    assert!(
        c.table
            .visible
            .borrow()
            .iter()
            .all(|r| c.table.cells.row_data(r.index).unwrap().ready)
    );
    c.completion(&view, first);
    checkbox_r4_settle_tracks(&view, &app, &c);
    let count = c.checked.get();
    close(view, app, c);
    assert_eq!(count, 3);
}
