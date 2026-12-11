// GPL-3.0-only. Actual-root header identity discriminator; separate from autonomous progression.
#[test]
fn s1_real_260_header_release_survives_owned_predecessor_caption_change() {
    let (sandbox, db) = fixture(260, true);
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view, c) = open(&app);
    checkbox_r3_settle(&view, &app, &c);
    checkbox_r3_songs(&view, &app, &c);
    checkbox_r4_show(&view, &c);
    let h = view.get_song_row_height();
    let x = view.get_song_viewport_x() + view.get_song_scroll_x() + h / 2.0;
    let y = view.get_song_viewport_y() + view.get_song_scroll_y() + h / 2.0;
    let before = c.table.improvement_capacity_state().3;
    checkbox_r4_click(&view, x, y);
    checkbox_r4_click(&view, x, y);
    assert_eq!(c.table.improvement_capacity_state().3, before + 2);
    let hy = view.get_song_viewport_y() - h / 2.0;
    checkbox_r4_click(&view, x, hy);
    assert_eq!(c.table.improvement_capacity_state().3, before + 3);
    assert!(view.get_table_all_checked());
    // Second distinct Down occurs after the first admitted All intent. Its
    // logical checked value/query/document stay equal across predecessor ACK.
    let scope = view.get_table_scope();
    let display = view.get_table_display();
    let document = c.table.capture_document();
    let caption = view.get_table_footer();
    let partial = view.get_table_selection_partial();
    checkbox_r4_pointer(&view, x, hy, true);
    let (kind, predecessor) = checkbox_r4_table_next(&view, &app, &c);
    assert_eq!(kind, "Point");
    c.completion(&view, predecessor);
    c.publish_selection_state(&view, &checkbox_r3_snapshot(&app));
    assert!(view.get_table_all_checked());
    assert_eq!(view.get_table_scope(), scope);
    assert_eq!(view.get_table_display(), display);
    assert_eq!(c.table.capture_document(), document);
    assert_eq!(view.get_table_selection_partial(), partial);
    assert_ne!(view.get_table_footer(), caption);
    let before_release = c.table.improvement_capacity_state().3;
    checkbox_r4_pointer(&view, x, hy, false);
    let released = c.table.improvement_capacity_state().3;
    let intended = view.get_table_all_checked();
    checkbox_r4_settle_tracks(&view, &app, &c);
    let checked = c.checked.get();
    close(view, app, c);
    assert_eq!(released, before_release + 1,
        "A caption-only predecessor publication must not lose this release");
    assert!(!intended);
    assert_eq!(checked, 0);
}

#[test]
fn s1_real_header_logical_authority_changes_still_cancel_held_release() {
    let (sandbox, db) = fixture(4, true);
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view, c) = open(&app);
    checkbox_r3_settle(&view, &app, &c);
    checkbox_r3_songs(&view, &app, &c);
    checkbox_r4_show(&view, &c);
    let h = view.get_song_row_height();
    let x = view.get_song_viewport_x() + view.get_song_scroll_x() + h / 2.0;
    let y = view.get_song_viewport_y() - h / 2.0;
    let scope = view.get_table_scope();
    let display = view.get_table_display();
    let document = c.table.capture_document().unwrap();
    for change in 0..9 {
        checkbox_r4_render(&view);
        let before = c.table.improvement_capacity_state().3;
        checkbox_r4_pointer(&view, x, y, true);
        match change {
            0 => view.set_table_selection_partial(true),
            1 => view.set_table_all_checked(true),
            2 => view.set_table_selection_ready(false),
            3 => view.set_table_scope("stale-scope".into()),
            4 => view.set_table_display("stale-display".into()),
            5 => view.set_metadata_dialog_open(true),
            6 => c.table.set_document(&view, None),
            7 => view.set_closing(true),
            8 => view.invoke_open_song_menu("test-held-header".into(), false, 0.0, 0.0),
            _ => unreachable!(),
        }
        checkbox_r4_pointer(&view, x, y, false);
        assert_eq!(c.table.improvement_capacity_state().3, before, "guard {change}");
        view.set_table_selection_partial(false);
        view.set_table_all_checked(false);
        view.set_table_selection_ready(true);
        view.set_table_scope(scope.clone());
        view.set_table_display(display.clone());
        view.set_metadata_dialog_open(false);
        view.set_closing(false);
        if change == 8 {view.invoke_dismiss_song_menu();}
        c.table.set_document(&view, Some(document));
    }
    assert!(checkbox_r3_snapshot(&app).selected.is_none());
    close(view, app, c);
}

#[test]
fn s1_real_260_two_explicit_header_clicks_without_interleave_have_even_parity() {
    let (sandbox, db) = fixture(260, true);
    db.close().unwrap();
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    let (view, c) = open(&app);
    checkbox_r3_settle(&view, &app, &c);
    checkbox_r3_songs(&view, &app, &c);
    checkbox_r4_show(&view, &c);
    let h = view.get_song_row_height();
    let x = view.get_song_viewport_x() + view.get_song_scroll_x() + h / 2.0;
    let hy = view.get_song_viewport_y() - h / 2.0;
    let before = c.table.improvement_capacity_state().3;
    checkbox_r4_click(&view, x, hy);
    checkbox_r4_click(&view, x, hy);
    assert_eq!(c.table.improvement_capacity_state().3, before + 2);
    assert!(!view.get_table_all_checked());
    checkbox_r4_settle_tracks(&view, &app, &c);
    let checked = c.checked.get();
    close(view, app, c);
    assert_eq!(checked, 0);
}
