// GPL-3.0-only. Frozen append into the actual group-root private fixture module.
#[test]
fn title_i2_component_startup_and_fixed_identity_fallback() {
    let view = crate::ui::tests::isolated_component();
    view.window().set_size(slint::PhysicalSize::new(1100, 800));
    view.set_rail_choice(1);
    assert_eq!(view.get_title_test_text().as_str(), "Songs");
    assert!(view.get_title_test_icon_default());
    view.set_field_table_mode(true);
    assert_eq!(view.get_title_test_text().as_str(), "Title");
    assert!(view.get_title_test_icon_default());
    // A different row at index0 cannot lend its identity to fixed Title.
    view.set_group_fields(ModelRc::new(slint::VecModel::from(vec![crate::ui::GroupFieldRow {
        token: "99".into(), label: "Other field".into(), icon_index: 2, selected: false,
    }])));
    assert_eq!(view.get_title_test_text().as_str(), "Title");
    assert!(view.get_title_test_icon_default());
    view.hide().unwrap();
    drop(view);
}

#[test]
fn title_i2_actual_settings_ack_sidebar_details_measurement_and_songs_navigation() {
    use kouphonic::library_fields::{FieldId, FieldIcon};
    let (sandbox, db) = fixture(4, false);
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view, c) = open(&app);
    view.set_rail_choice(1);
    let editor = crate::ui::field_settings_binding::register(&view, &app);
    let project = || {
        if let Some(snapshot) = app.snapshot() {
            crate::ui::field_settings_binding::present(&view, &snapshot, &editor);
            c.present(&view, &snapshot);
        }
    };
    until(|| { project(); c.groups.borrow().proof().is_some() && c.pending.borrow().is_empty() });
    let _ = view.window().take_snapshot().unwrap();
    let width_before = view.get_sidebar_label_width();
    let label = "Track name — Ωmega title for every song";
    view.invoke_field_open("1".into(), view.get_field_revision());
    assert!(view.get_field_popup());
    view.invoke_field_name_edited(label.into());
    view.invoke_field_icon_edited(2); // Album in the existing fixed icon model.
    assert!(view.get_field_error().is_empty());
    view.invoke_field_commit();
    assert!(view.get_field_busy(), "Title Save not admitted: {}", view.get_field_error());
    until(|| {
        project();
        !view.get_field_busy() && app.snapshot().is_some_and(|s| {
            s.fields.actions_current() && s.metadata.save_durable
                && s.fields.registry.as_ref().is_some_and(|r| {
                    r.field(FieldId::TITLE).is_some_and(|f| f.name == label && f.icon == FieldIcon::Album)
                })
        }) && c.groups.borrow().proof().is_some() && c.pending.borrow().is_empty()
    });
    let rail = view.get_group_fields();
    assert_eq!(rail.row_data(0).unwrap().token.as_str(), "1");
    assert_eq!(rail.iter().filter(|r| r.token == "1").count(), 1);
    assert_eq!(rail.row_data(0).unwrap().label.as_str(), label);
    assert_eq!(rail.row_data(0).unwrap().icon_index, 2);
    drop(rail);
    assert_eq!(view.get_title_test_text().as_str(), label);
    assert_eq!(view.get_title_test_accessible().as_str(), label);
    assert!(view.get_title_test_icon_album());
    assert!(view.get_sidebar_labels().split('\n').any(|s| s == label));
    let _ = view.window().take_snapshot().unwrap();
    assert!(view.get_sidebar_label_width() > width_before + 40., "wide Unicode Title was not measured");
    let pixels = view.window().take_snapshot().unwrap();
    let output = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().join("title-sidebar-after.png");
    image::save_buffer(output, pixels.as_bytes(), pixels.width(), pixels.height(), image::ColorType::Rgba8).unwrap();
    let title = view.get_field_settings_rows().row_data(0).unwrap();
    assert_eq!(title.token.as_str(), "1");
    assert!(title.locked && title.songs && title.sidebar);
    assert_eq!(view.get_field_title_role_index(), 1);
    let request = checkbox_r3_snapshot(&app).metadata.save_request;
    view.invoke_field_visibility("1".into(), true, false, view.get_field_revision());
    view.invoke_field_visibility("1".into(), false, false, view.get_field_revision());
    view.invoke_field_reorder("1".into(), 2, view.get_field_revision());
    view.invoke_field_delete("1".into(), view.get_field_revision());
    assert_eq!(checkbox_r3_snapshot(&app).metadata.save_request, request);
    let registry = checkbox_r3_snapshot(&app).fields.registry.unwrap();
    assert_eq!(registry.fields[0].id, FieldId::TITLE);
    assert!(registry.fields[0].songs && registry.fields[0].sidebar);
    drop(registry);
    // Enter an actual filtered group before activating the existing first button.
    let row = view.get_group_values().row_data(0).unwrap();
    view.invoke_group_opened(row.token, view.get_group_scope(), view.get_group_display());
    until(|| { project(); view.get_group_tracks() && c.fields.query.borrow().group().is_some() });
    let _ = view.window().take_snapshot().unwrap();
    let rect = view.get_sidebar_controls().row_data(0).unwrap();
    let position = slint::LogicalPosition::new(rect.x + rect.width * 0.5, rect.y + rect.height * 0.5);
    use slint::platform::{PointerEventButton, WindowEvent};
    view.window().dispatch_event(WindowEvent::PointerMoved { position });
    view.window().dispatch_event(WindowEvent::PointerPressed { position, button: PointerEventButton::Left });
    view.window().dispatch_event(WindowEvent::PointerReleased { position, button: PointerEventButton::Left });
    until(|| {
        project();
        view.get_section() == 0 && !view.get_group_tracks()
            && c.fields.field.get().is_none()
            && c.fields.query.borrow().field() == Some(FieldId::TITLE)
            && c.fields.query.borrow().group().is_none()
            && c.fields.rows.row_count() == 4
            && c.table.selection_ready() && c.pending.borrow().is_empty()
    });
    assert_eq!(view.get_title_test_text().as_str(), label);
    assert!(view.get_title_test_icon_album());
    drop(editor);
    close(view, app, c);
}
