// GPL-3.0-only. Actual-root held-catalog navigation discriminator.
#[test]
fn catalog_loading_r5_root_actual_save_refuses_original_catalog_without_loading_or_replay() {
    let (sandbox, db) = fixture(4, false);
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view, c) = open(&app);
    renewal_settle(&view, &app, &c);
    let snapshot = checkbox_r3_snapshot(&app);
    let proof = snapshot.fields.action_proof().unwrap();
    c.request_current_group_checks_page(&view);
    let stamp = c.fields.catalog.get().unwrap();
    assert!(c.fields.browser.borrow().loading);
    c.fields.catalog_wanted.set(false);
    assert!(c.enqueue_proved(
        Client::Catalog,
        Route::FieldCatalog(stamp),
        w::Request::FieldGroups {
            field: stamp.field,
            registry: stamp.registry,
            after: None
        },
        c.fields.catalog_proof.get(),
    ));
    c.stop_continuation();
    let baseline = snapshot.metadata.saved.registry().unwrap();
    let request = app.allocate_settings_request().unwrap();
    until(|| {
        match app.try_save_fields_with_proof(baseline.clone(), baseline.clone(), request, proof) {
            Ok(()) => true,
            Err(kouphonic::application::CommandAdmission::Busy) => false,
            other => panic!("Unexpected exact Save admission: {other:?}"),
        }
    });
    // Actual Save synchronously closes the original proof gate. Only the
    // retained, definitely unsent FieldGroups request may be dispatched here.
    until(|| {
        c.stop_continuation();
        assert!(
            c.pending
                .borrow()
                .iter()
                .filter(|p| p.client == Client::Catalog)
                .all(|p| p.request.is_some()),
            "Old proof unexpectedly admitted SQL work"
        );
        c.dispatch();
        c.stop_continuation();
        c.free(Client::Catalog)
    });
    assert!(c.fields.catalog.get().is_none());
    assert!(!c.fields.catalog_wanted.get());
    assert!(
        !c.fields.browser.borrow().loading && !view.get_group_loading(),
        "Known nonadmission left an ownerless catalog loading predicate"
    );
    until(|| {
        app.snapshot()
            .is_some_and(|s| s.fields.actions_current() && s.fields.action_proof() != Some(proof))
    });
    renewal_settle(&view, &app, &c);
    assert!(c.fields.catalog.get().unwrap().request > stamp.request);
    close(view, app, c);
}

#[test]
fn catalog_loading_r5_root_away_back_keeps_original_catalog_owner() {
    let (sandbox, db) = fixture(4, false);
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view, c) = open(&app);
    renewal_settle(&view, &app, &c);
    let original_scope = c.groups.borrow().scope().unwrap();
    let original_row = view.get_group_values().row_data(0).unwrap();
    let old_scope = view.get_group_scope();
    let old_display = view.get_group_display();
    c.request_current_group_checks_page(&view);
    let original_stamp = c.fields.catalog.get().unwrap();
    let held = renewal_hold_catalog(&view, &app, &c);
    let ticket = held.local_ticket;
    let rows = view.get_group_values();
    assert!(c.fields.browser.borrow().loading);
    view.invoke_navigate(2);
    assert!(
        !c.fields.browser.borrow().loading && !view.get_group_loading(),
        "the replaced visit retained its obsolete browser loading authority"
    );
    assert!(std::ptr::eq(
        rows.as_any(),
        view.get_group_values().as_any()
    ));
    assert!(
        c.fields
            .browser
            .borrow()
            .capture(&original_row.token, &old_scope, &old_display)
            .is_err()
    );
    assert!(c.groups.borrow().proof().is_none());
    for _ in 0..3 {
        pump(&view, &app, &c);
        c.stop_continuation();
        assert!(
            c.pending
                .borrow()
                .iter()
                .any(|p| p.client == Client::Catalog && p.local == ticket && p.request.is_none())
        );
    }
    renewal_field(&view, "2");
    // The ordinary owner may wait for the original rich reply's release before
    // replacement work. Return through the real callback, then consume exactly
    // that original reply; do not force a second demand/consumer around it.
    assert!(
        c.pending
            .borrow()
            .iter()
            .any(|p| p.client == Client::Catalog && p.local == ticket && p.request.is_none())
    );
    let before = c.groups.borrow().renewal_test_page();
    let errors = c.error_serial.get();
    c.completion(&view, held);
    assert!(c.fields.catalog.get().is_none());
    assert_eq!(c.groups.borrow().renewal_test_page(), before);
    assert!(!c.fields.catalog_wanted.get() && !view.get_group_loading());
    assert_eq!(c.error_serial.get(), errors);
    drop(rows);
    renewal_settle(&view, &app, &c);
    assert!(c.fields.catalog.get().unwrap().request > original_stamp.request);
    let final_scope = c.groups.borrow().scope().unwrap();
    let checked = c.groups.borrow().checked();
    assert!(!view.get_group_loading());
    assert_ne!(final_scope, original_scope);
    close(view, app, c);
    assert_eq!(checked, 0);
}
