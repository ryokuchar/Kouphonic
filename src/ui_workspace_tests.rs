//! GPL-3.0-only. Real generated Slint layout and retained-model regressions.
#[path = "../dev/tests/native_render_input_r2.rs"]
mod native_render_input_r2;
#[path = "../dev/tests/workspace_overview_root.rs"]
mod workspace_overview_root;
use super::tests::{assert_rendered_song_contained, isolated_component};
use super::*;

fn information_popup_fixture(view:&MainWindow) {
    view.set_information_has_target(true);view.set_information_token("generated-info-target".into());
    let weak=view.as_weak();view.on_information_open(move |_|{if let Some(view)=weak.upgrade(){view.invoke_show_information_popup();}});
}

#[test]
fn card_information_keyboard_open_escape_preserves_every_existing_destination() {
    let view = isolated_component();information_popup_fixture(&view);
    view.set_ready(true);
    view.set_fields_available(true);
    view.set_detail_available(true);
    view.set_motion_speed_index(3);
    let model = Rc::new(ContinuousModel::new());
    model.update(1000, PageStamp::default(), &[], [0, 128]).unwrap();
    let rows = ModelRc::from(Rc::new(ContinuousListModel(model.clone())));
    view.set_rows(rows.clone()); view.set_detail_model(rows);
    view.set_song_data(ModelRc::from(model.clone())); view.set_detail_data(ModelRc::from(model));
    view.set_detail_token("retained-playlist".into());
    view.set_field_search_text("Unicode 検索".into()); view.set_field_search_context("field-visit".into());
    view.set_playlist_search_text("Playlist 検索".into()); view.set_playlist_search_context("playlist-visit".into());
    let navigation = Rc::new(Cell::new(0)); let record = navigation.clone();
    view.on_collection_navigation(move |_| record.set(record.get()+1));
    view.show().unwrap();
    for (width,height) in [(624.,441.),(1280.,800.),(1600.,900.)] {
        view.window().set_size(slint::LogicalSize::new(width,height));
        for (section,nested,field) in [(0,false,"1"),(1,false,"1"),(4,false,"1"),(5,false,"Artist"),(5,false,"Album"),(5,false,"Genre"),(5,false,"Composer"),(0,true,"Artist"),(0,true,"Album"),(0,true,"Genre"),(0,true,"Composer")] {
            view.invoke_navigate(section); view.set_group_tracks(nested); view.set_group_field_token(field.into());
            view.set_group_scope("group-visit".into()); view.set_group_display("group-display".into());
            view.set_shown_scene(view.get_target_scene());
            slint::platform::update_timers_and_animations();
            view.invoke_jump_song(18); view.invoke_jump_detail(19);
            let selected=view.get_selected_index(); let detail_selected=view.get_detail_selected();
            let song_scroll=view.get_song_scroll_y(); let detail_scroll=view.get_detail_scroll_y();
            let before=navigation.get();
            view.invoke_focus_metadata_card(); super::tests::key(&view,slint::platform::Key::Return);
            let _=view.window().take_snapshot().unwrap();
            assert_eq!(view.get_section(),section,"Information must cover {field}/{nested}, not navigate");
            assert_eq!(navigation.get(),before); assert!(view.get_main_content_visible());
            assert!(view.get_information_popup() && view.get_table_modal_blocked());
            if width == 1280. {
                use slint::private_unstable_api::re_exports::{AccessibilityAction, AccessibleStringProperty, ItemRc, WindowInner};
                let mut stack=vec![ItemRc::new_root(WindowInner::from_pub(view.window()).component())];
                let mut back=None;
                while let Some(item)=stack.pop() {
                    if item.is_visible() && item.accessible_string_property(AccessibleStringProperty::Label).as_deref()==Some("Close details") {back=Some(item.clone());}
                    let mut child=item.first_child();while let Some(item)=child {child=item.next_sibling();stack.push(item);}
                }
                back.expect("The actual Information Close control must be visible").accessible_action(&AccessibilityAction::Default);
            } else { super::tests::key(&view,slint::platform::Key::Escape); }
            let _=view.window().take_snapshot().unwrap();
            assert_eq!(view.get_section(),section); assert_eq!(view.get_group_tracks(),nested);
            assert_eq!(view.get_group_field_token(),field); assert_eq!(navigation.get(),before);
            assert!(view.get_main_content_visible());
            assert_eq!(view.get_selected_index(),selected); assert_eq!(view.get_detail_selected(),detail_selected);
            assert_eq!(view.get_song_scroll_y(),song_scroll); assert_eq!(view.get_detail_scroll_y(),detail_scroll);
            assert_eq!(view.get_field_search_text(),"Unicode 検索"); assert_eq!(view.get_field_search_context(),"field-visit");
            assert_eq!(view.get_playlist_search_text(),"Playlist 検索"); assert_eq!(view.get_playlist_search_context(),"playlist-visit");
            assert_eq!(view.get_detail_token(),"retained-playlist"); assert_eq!(view.get_group_scope(),"group-visit");
        }
    }
    view.hide().unwrap();
}

#[test]
fn card_shared_return_restores_covered_artwork_then_underlying_visit() {
    let view=isolated_component();information_popup_fixture(&view);view.set_ready(true);view.set_motion_speed_index(3);
    view.invoke_navigate(5);view.set_group_field_token("Artist".into());
    view.show().unwrap();view.window().set_size(slint::LogicalSize::new(1280.,800.));let _=view.window().take_snapshot().unwrap();
    view.invoke_toggle_artwork();assert!(view.get_lyrics_visible());
    view.invoke_focus_metadata_card();super::tests::key(&view,slint::platform::Key::Return);
    let _=view.window().take_snapshot().unwrap();
    assert_eq!(view.get_section(),5);assert!(view.get_information_popup() && view.get_lyrics_visible());assert!(!view.get_main_content_visible());
    super::tests::key(&view,slint::platform::Key::Escape);
    assert!(view.get_lyrics_visible());assert_eq!(view.get_section(),5);
    super::tests::key(&view,slint::platform::Key::Escape);
    assert!(!view.get_lyrics_visible());assert!(view.get_main_content_visible());assert_eq!(view.get_group_field_token(),"Artist");
    view.hide().unwrap();
}

#[test]
fn shell_eq_and_picker_follow_window_bounds_during_resize() {
    let view=isolated_component();view.set_ready(true);view.set_motion_speed_index(3);
    view.show().unwrap();
    for (width,height,font) in [(624.,441.,40.),(1000.,700.,14.),(1600.,900.,40.)] {
        view.window().set_size(slint::LogicalSize::new(width,height));view.set_song_font_size(font);
        view.set_eq_visible(true);view.set_eq_dialog(3);
        for progress in [0.,0.5,1.] {
            view.set_eq_editor_progress(progress);view.set_eq_dialog_progress(progress);
            let _=view.window().take_snapshot().unwrap();
            let window_height = view.window().size().height as f32 / view.window().scale_factor();
            assert!((view.get_popup_available_bottom() - window_height).abs() < 0.1);
            for (top, height) in [
                (view.get_eq_panel_y(), view.get_eq_panel_height()),
                (view.get_eq_profile_dialog_y(), view.get_eq_profile_dialog_height()),
            ] {
                assert!((top - 8.).abs() < 0.1);
                assert!((top + height - window_height + 8.).abs() < 0.1);
            }
        }
        view.set_eq_visible(false);view.set_eq_dialog(0);view.set_picker_session("shell-bound".into());view.set_destination_picker_open(true);
        let _=view.window().take_snapshot().unwrap();let rect=view.get_picker_surface_rect();
        assert!((rect.y - 8.).abs() < 0.1);
        assert!((rect.y + rect.height - view.get_popup_available_bottom() + 8.).abs() < 0.1);
        view.set_destination_picker_open(false);
    }
    view.hide().unwrap();
}

#[test]
fn shell_queue_follow_exposure_tracks_modals_geometry_and_support_card_visibility() {
    let view=isolated_component();information_popup_fixture(&view);view.set_ready(true);view.set_motion_speed_index(3);
    view.show().unwrap();view.window().set_size(slint::LogicalSize::new(1280.,800.));
    let _=view.window().take_snapshot().unwrap();
    view.set_queue_available(false);assert!(view.get_queue_follow_visible(),"Follow exposure is independent of action readiness");
    view.invoke_open_information();assert!(!view.get_queue_follow_visible(),"Details blocks the underlying queue");view.invoke_dismiss_information_popup();
    view.invoke_toggle_artwork();assert!(view.get_queue_follow_visible());
    view.set_eq_visible(true);assert!(!view.get_queue_follow_visible());
    view.set_eq_visible(false);assert!(view.get_queue_follow_visible());
    view.invoke_navigate(2);assert!(!view.get_queue_follow_visible());
    view.invoke_navigate(0);let _=view.window().take_snapshot().unwrap();assert!(view.get_queue_follow_visible());
    view.set_closing(true);assert!(!view.get_queue_follow_visible());
    view.hide().unwrap();
}

#[test]
fn workspace_native_restore_cannot_leave_an_undersized_scaled_client() {
    let view = isolated_component();
    view.show().unwrap();
    for scale in [1.0, 2.0] {
        view.window()
            .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged {
                scale_factor: scale,
            });
        view.window().set_size(slint::PhysicalSize::new(
            (390.0 * scale) as u32,
            (280.0 * scale) as u32,
        ));
        ensure_usable_client_size(&view);
        let size = view.window().size();
        assert!(size.width as f32 / scale >= view.get_minimum_client_width());
        assert!(size.height as f32 / scale >= view.get_minimum_client_height());
        view.window().set_size(slint::PhysicalSize::new(
            (1000.0 * scale) as u32,
            (700.0 * scale) as u32,
        ));
        ensure_usable_client_size(&view);
        let size = view.window().size();
        assert_eq!(size.width as f32 / scale, 1000.);
        assert_eq!(size.height as f32 / scale, 700.);
    }
    view.hide().unwrap();
}

#[test]
fn workspace_modes_and_passive_regions_fit_while_songs_stays_in_view() {
    let view = isolated_component();
    configure_window_palette(&view);
    view.set_rail_choice(1);
    view.set_ready(true);
    view.show().unwrap();
    for (w, h, expected) in [
        (624., 441., 0),
        (1000., 700., 0),
        (1280., 800., 1),
        (1600., 900., 2),
        (1600., 1400., 1),
    ] {
        view.window().set_size(slint::LogicalSize::new(w, h));
        slint::platform::update_timers_and_animations();
        assert_eq!(view.get_workspace_mode(), expected, "{w} x {h}");
        assert!(view.get_workspace_library_width() >= 228.);
        assert!(view.get_workspace_library_height() >= 80.);
        assert!(view.get_workspace_library_height() < h - view.get_dock_height());
        assert!(view.get_workspace_support_height() >= view.get_workspace_support_visible_height());
        if expected == 0 {
            assert!(view.get_workspace_queue_y() < view.get_workspace_information_y());
            assert!(view.get_workspace_information_y() < view.get_workspace_artwork_y());
            assert!(!view.get_lyrics_visible());
            assert!(view.get_songs_visible());
        }
    }
    view.window().set_size(slint::LogicalSize::new(624., 441.));
    view.set_seek_reason("Seeking unavailable while duration is unknown.".into());
    view.set_time_label("0:00 / duration unknown".into());
    view.set_notification_error("A visible source error.".into());
    assert!(view.get_workspace_library_height() >= 80.);
    assert_eq!(
        view.get_workspace_support_height(),
        view.get_workspace_support_visible_height()
    );
    assert_eq!(view.get_dock_controls_y(), 8.);
    assert!(view.get_dock_transport_x() + 144. < view.get_dock_volume_lane_x());
    assert!(
        view.get_dock_volume_lane_x() + view.get_dock_volume_lane_width()
            <= view.get_dock_row_width() + 0.1
    );
    assert_eq!(view.get_time_label(), "0:00 / duration unknown");
    // Optional owned-artifact export of this real headless Slint rendering.
    // Native-window screenshots are recorded separately by the UIA harness.
    if let Some(path) = std::env::var_os("KOUPHONIC_UI_QA_SNAPSHOT") {
        use std::io::Write;
        let image = view.window().take_snapshot().unwrap();
        let mut file = std::fs::File::create_new(path).unwrap();
        write!(file, "P6\n{} {}\n255\n", image.width(), image.height()).unwrap();
        for pixel in image.as_slice() {
            file.write_all(&[pixel.r, pixel.g, pixel.b]).unwrap();
        }
    }
    view.hide().unwrap();
}

#[test]
fn workspace_repeated_resize_and_view_return_keep_selection_focus_and_model() {
    let view = isolated_component();
    configure_window_palette(&view);
    view.set_motion_speed_index(3);
    let budget = crate::page::PageBudget::new();
    let mut rows = budget.reserve().unwrap();
    let stamp = PageStamp::default();
    for id in 1..=MAX_PAGE_ROWS as i64 {
        rows.push_projection(TrackId::new(id).unwrap(), &format!("Song {id}"), "", "").unwrap();
    }
    let model = Rc::new(ContinuousModel::new());
    model
        .update(100_000, stamp, &[rows.finish(stamp)], [0, 128])
        .unwrap();
    view.set_rows(ModelRc::from(Rc::new(ContinuousListModel(model.clone()))));
    view.set_song_data(ModelRc::from(model.clone()));
    view.set_ready(true);
    view.set_rail_choice(1);
    view.show().unwrap();
    view.window().set_size(slint::LogicalSize::new(1000., 700.));
    view.invoke_focus_songs();
    view.invoke_jump_song(18);
    for _ in 0..3 {
        for (w, h) in [(1600., 900.), (624., 441.), (1280., 800.), (1000., 700.)] {
            view.window().set_size(slint::LogicalSize::new(w, h));
            assert_eq!(view.get_selected_index(), 18);
            assert_rendered_song_contained(&view);
            assert!(view.get_song_rendered_slots() <= 128);
            assert_eq!(model.row_count(), 100_000);
        }
        for section in [1, 2, 0] {
            view.set_section(section);
        }
        view.invoke_focus_songs();
        assert_eq!(view.get_selected_index(), 18);
        assert_rendered_song_contained(&view);
        for rail in [0, 1] {
            view.set_rail_choice(rail);
            assert_rendered_song_contained(&view);
        }
    }
    view.hide().unwrap();
}

#[test]
fn artwork_focus_replaces_table_preserves_state_and_blocks_hidden_table_actions() {
    let view = isolated_component();
    view.set_ready(true);
    view.set_rail_choice(1);
    let model = Rc::new(ContinuousModel::new());
    model
        .update(1000, PageStamp::default(), &[], [0, 128])
        .unwrap();
    view.set_rows(ModelRc::from(Rc::new(ContinuousListModel(model.clone()))));
    view.set_song_data(ModelRc::from(model));
    view.show().unwrap();
    for (w, h) in [(624., 441.), (1280., 800.), (1600., 900.)] {
        view.window().set_size(slint::LogicalSize::new(w, h));
        view.invoke_focus_songs();
        view.invoke_jump_song(18);
        let selected = view.get_selected_index();
        let scroll = view.get_song_scroll_y();
        view.invoke_toggle_artwork();
        assert!(!view.get_songs_visible());
        assert!(view.get_lyrics_visible());
        assert!(view.get_artwork_focused());
        assert!(!view.invoke_table_tab(false));
        view.invoke_focus_table_control(0);
        view.invoke_jump_song(20);
        assert_eq!(view.get_selected_index(), selected);
        assert_eq!(view.get_song_scroll_y(), scroll);
        assert_eq!(view.get_focused_table_control(), -1);
        view.invoke_toggle_artwork();
        assert!(view.get_songs_visible());
        assert!(!view.get_lyrics_visible());
        assert_eq!(view.get_selected_index(), selected);
        assert_eq!(view.get_song_scroll_y(), scroll);
    }
    view.invoke_toggle_artwork();
    view.set_section(2);
    slint::platform::update_timers_and_animations();
    view.set_section(0);
    slint::platform::update_timers_and_animations();
    assert!(!view.get_artwork_focus());
    view.hide().unwrap();
}

#[test]
fn continuity_artwork_cover_preserves_every_destination_and_retires_hidden_input() {
    let view = isolated_component();
    view.set_ready(true);
    view.set_fields_available(true);
    view.set_detail_available(true);
    view.set_motion_speed_index(3);
    let model = Rc::new(ContinuousModel::new());
    model
        .update(1000, PageStamp::default(), &[], [0, 128])
        .unwrap();
    let rows = ModelRc::from(Rc::new(ContinuousListModel(model.clone())));
    view.set_rows(rows.clone());
    view.set_detail_model(rows);
    view.set_song_data(ModelRc::from(model.clone()));
    view.set_detail_data(ModelRc::from(model));
    view.set_detail_token("nested-playlist".into());
    view.set_group_field_token("nested-field".into());
    view.set_group_scope("group-visit".into());
    view.set_group_display("group-display".into());
    view.set_field_search_text("Unicode 検索".into());
    view.set_field_search_context("field-search-visit".into());
    view.set_playlist_search_text("Playlist 検索".into());
    view.set_playlist_search_context("playlist-search-visit".into());
    let navigation = Rc::new(Cell::new(0));
    let observed = navigation.clone();
    view.on_collection_navigation(move |_| observed.set(observed.get() + 1));
    view.show().unwrap();
    for (width, height) in [(624., 441.), (1280., 800.), (1600., 900.)] {
        view.window()
            .set_size(slint::LogicalSize::new(width, height));
        for (section, group_tracks) in [
            (0, false),
            (0, true),
            (1, false),
            (3, false),
            (4, false),
            (5, false),
        ] {
            view.invoke_navigate(section);
            view.set_group_tracks(group_tracks);
            view.set_shown_scene(view.get_target_scene());
            view.set_selected_index(18);
            view.set_detail_selected(19);
            let prior = navigation.get();
            view.invoke_toggle_artwork();
            view.set_shown_scene(view.get_target_scene());
            assert_eq!(view.get_section(), section);
            assert_eq!(view.get_group_tracks(), group_tracks);
            assert!(view.get_lyrics_visible());
            assert!(!view.get_main_content_visible());
            assert!(!view.get_track_viewport_active());
            assert!(view.get_artwork_focused());
            assert!(!view.invoke_table_tab(false));
            view.invoke_request_table_keyboard(20, 0);
            view.invoke_jump_detail(20);
            view.invoke_jump_song(20);
            assert_eq!(view.get_selected_index(), 18);
            assert_eq!(view.get_detail_selected(), 19);
            view.invoke_toggle_artwork();
            view.set_shown_scene(view.get_target_scene());
            assert!(!view.get_lyrics_visible());
            assert!(view.get_main_content_visible());
            assert_eq!(view.get_section(), section);
            assert_eq!(view.get_group_tracks(), group_tracks);
            assert_eq!(
                navigation.get(),
                prior,
                "Cover must emit no navigation callback"
            );
            assert_eq!(view.get_detail_token().as_str(), "nested-playlist");
            assert_eq!(view.get_group_scope().as_str(), "group-visit");
            assert_eq!(view.get_group_display().as_str(), "group-display");
            assert_eq!(view.get_field_search_text().as_str(), "Unicode 検索");
            assert_eq!(
                view.get_field_search_context().as_str(),
                "field-search-visit"
            );
            assert_eq!(view.get_playlist_search_text().as_str(), "Playlist 検索");
            assert_eq!(
                view.get_playlist_search_context().as_str(),
                "playlist-search-visit"
            );
        }
    }
    view.invoke_toggle_artwork();
    view.invoke_navigate(2);
    assert!(!view.get_lyrics_visible());
    assert!(!view.get_artwork_focus());
    view.hide().unwrap();
}

#[test]
fn information_review_retired_popup_controls_cannot_submit() {
    use slint::private_unstable_api::re_exports::{AccessibilityAction,AccessibleStringProperty,ItemRc,WindowInner};
    fn controls(item:ItemRc,out:&mut Vec<ItemRc>){
        if item.is_accessible() && matches!(item.accessible_string_property(AccessibleStringProperty::Label).as_deref(),Some("First page / Retry"|"More values")){out.push(item.clone());}
        let mut child=item.first_child();while let Some(item)=child{child=item.next_sibling();controls(item,out);}
    }
    let view=isolated_component();view.set_ready(true);view.set_motion_speed_index(3);view.set_information_has_target(true);
    let body=ModelRc::new(slint::VecModel::from((0..180).map(|i|SharedString::from(format!("Field {i}: generated Unicode 音"))).collect::<Vec<_>>()));
    view.set_metadata_details_body(body.clone());view.set_metadata_details_next(true);
    let pages=Rc::new(Cell::new(0));let calls=pages.clone();view.on_metadata_page(move |_|calls.set(calls.get()+1));
    view.show().unwrap();view.window().set_size(slint::LogicalSize::new(1280.,800.));view.set_shown_scene(view.get_target_scene());
    view.invoke_show_information_popup();let _=view.window().take_snapshot().unwrap();
    let mut held=Vec::new();controls(ItemRc::new_root(WindowInner::from_pub(view.window()).component()),&mut held);assert!(!held.is_empty());
    view.invoke_dismiss_information_popup();let _=view.window().take_snapshot().unwrap();
    for item in held {assert!(!item.is_visible());item.accessible_action(&AccessibilityAction::Default);}
    assert_eq!(pages.get(),0);assert_eq!(view.get_metadata_details_body().row_data(17),body.row_data(17));
    view.hide().unwrap();
}

#[test]
fn dock_is_one_row_long_metadata_elides_and_short_warning_is_compact() {
    let view = isolated_component();
    view.show().unwrap();
    for (w, h) in [(624., 441.), (740., 600.), (1280., 800.), (1600., 900.)] {
        view.window().set_size(slint::LogicalSize::new(w, h));
        let height = view.get_dock_height();
        view.set_playing_label("Long Unicode title 音楽 repeated ".repeat(20).into());
        view.set_status("Long status ".repeat(20).into());
        assert_eq!(view.get_dock_height(), height);
        assert_eq!(view.get_dock_controls_y(), 8.);
        assert!(view.get_dock_transport_x() + 144. < view.get_dock_volume_lane_x());
        view.set_notification_error("Playback stopped: Native(UnsupportedFormat)".into());
        let short = view.get_warning_height();
        assert!((48. ..82.).contains(&short), "{w}: {short}");
        view.set_notification_error("Long error with Unicode 音楽. ".repeat(100).into());
        assert!(view.get_warning_height() >= short);
        assert!(view.get_warning_height() <= 205.);
        view.set_notification_error("".into());
        assert_eq!(view.get_warning_height(), 0.);
    }
    view.hide().unwrap();
}

#[test]
fn dock_three_transport_contract_never_exposes_complete_stop() {
    let source = include_str!("main_window.slint");
    let transport = source
        .split("transport := ContextMenuArea {")
        .nth(1)
        .unwrap()
        .split("eq-layer := Rectangle {")
        .next()
        .unwrap();
    assert_eq!(
        transport.matches("Button {").count(),
        3,
        "The central transport is exactly Previous, Play/Pause, Next"
    );
    assert!(!source.contains("stop.svg"));
    assert!(!source.contains("callback stop;"));
    assert!(!source.contains("root.stop()"));
    assert!(!source.contains("accessible-label: \"Stop\""));
    assert!(!source.contains("title: \"Stop\""));
    assert!(source.contains("../assets/icons/equalizer.svg"));
}

#[test]
fn dock_narrow_priority_clips_whole_controls_without_stacking_or_center_input_loss() {
    use slint::platform::{PointerEventButton, WindowEvent};
    fn actual_rect(view:&MainWindow,label:&str)->CardRect {
        use slint::private_unstable_api::re_exports::{AccessibleStringProperty,ItemRc,WindowInner};
        let mut stack=vec![ItemRc::new_root(WindowInner::from_pub(view.window()).component())];
        while let Some(item)=stack.pop() {
            if item.is_visible() && item.accessible_string_property(AccessibleStringProperty::Label).as_deref()==Some(label) {
                let rect=item.geometry();let origin=item.map_to_window(rect.origin);
                return CardRect{x:origin.x,y:origin.y,width:rect.size.width,height:rect.size.height};
            }
            let mut child=item.first_child();while let Some(item)=child {child=item.next_sibling();stack.push(item);}
        }
        panic!("Missing visible actual dock control: {label}");
    }
    let view = isolated_component();
    view.set_ready(true);
    view.set_can_play(true);
    view.set_gain_percent(20.);
    let opened = Rc::new(Cell::new(0));
    let record = opened.clone();
    view.on_eq_open(move || record.set(record.get() + 1));
    let toggles = Rc::new(Cell::new(0));
    let record = toggles.clone();
    view.on_play_pause(move || record.set(record.get() + 1));
    view.show().unwrap();
    for font in [10., 14., 36., 40.] {
        view.set_song_font_size(font);
        let mut row_height = None;
        for width in [624., 740., 760., 1000., 1600.] {
            view.window().set_size(slint::LogicalSize::new(width, 900.));
            let _ = view.window().take_snapshot().unwrap();
            let height = view.get_dock_row_height();
            assert_eq!(
                *row_height.get_or_insert(height),
                height,
                "No stacked row at {width}/{font}"
            );
            let center = view.get_dock_transport_x();
            assert!(center >= 0. && center + 144. <= view.get_dock_row_width());
            assert!(center + 144. < view.get_dock_volume_lane_x());
            let previous=actual_rect(&view,"Previous");
            let row_origin=previous.x-view.get_dock_transport_x();
            let lane_left=row_origin+view.get_dock_volume_lane_x();
            if view.get_dock_eq_visible() {
                assert!(actual_rect(&view,"Equalizer and ReplayGain").x >= lane_left-0.5);
            }
            if view.get_dock_mute_visible() {
                assert!(actual_rect(&view,"Mute").x >= lane_left-0.5);
            }
            // Actual center hit remains usable even when auxiliary controls hide.
            let play=actual_rect(&view,"Play");
            let position = slint::LogicalPosition::new(play.x+play.width/2.,play.y+play.height/2.);
            println!("DOCK_ACTUAL width={width} font={font} play={play:?} lane_left={lane_left} eq={} mute={}",view.get_dock_eq_visible(),view.get_dock_mute_visible());
            let before_center = toggles.get();
            for event in [
                WindowEvent::PointerPressed {
                    position,
                    button: PointerEventButton::Left,
                },
                WindowEvent::PointerReleased {
                    position,
                    button: PointerEventButton::Left,
                },
            ] {
                view.window().dispatch_event(event);
            }
            assert_eq!(
                toggles.get(),
                before_center + 1,
                "Exactly one center hit at {width}/{font}"
            );
            if !view.get_dock_eq_visible() {
                let position = slint::LogicalPosition::new(
                    row_origin + view.get_dock_volume_x() + 20.,
                    play.y+play.height/2.,
                );
                for event in [
                    WindowEvent::PointerPressed {
                        position,
                        button: PointerEventButton::Left,
                    },
                    WindowEvent::PointerReleased {
                        position,
                        button: PointerEventButton::Left,
                    },
                ] {
                    view.window().dispatch_event(event);
                }
                assert_eq!(opened.get(), 0, "Hidden EQ cannot consume pointer input");
            }
        }
    }
    view.set_song_font_size(40.);
    view.window().set_size(slint::LogicalSize::new(624., 900.));
    assert!(!view.get_dock_eq_visible());
    view.hide().unwrap();
}

#[test]
fn eq_graph_keeps_readable_width_and_the_profile_dialog_stays_compact() {
    let view = isolated_component();
    view.set_motion_speed_index(3);
    view.show().unwrap();
    slint::platform::update_timers_and_animations();
    view.set_eq_visible(true);
    view.set_eq_dialog(3);
    view.set_eq_editor_progress(1.);
    view.set_eq_dialog_progress(1.);
    for (width, height, panel_width) in [(624., 441., 552.), (1000., 700., 928.), (1600., 1000., 960.)] {
        view.window()
            .set_size(slint::LogicalSize::new(width, height));
        slint::platform::update_timers_and_animations();
        let _ = view.window().take_snapshot().unwrap();
        assert!((view.get_eq_panel_x() - (width - panel_width) / 2.).abs() < 0.1);
        assert!((view.get_eq_panel_width() - panel_width).abs() < 0.1);
        let profile_width = view.get_eq_profile_dialog_width();
        assert!(profile_width >= 240. && profile_width <= width - 72. + 0.1);
        assert!(profile_width <= 540. && profile_width < view.get_eq_panel_width());
        let top = view.get_notification_stack_height() + 8.;
        for (y, h) in [
            (view.get_eq_panel_y(), view.get_eq_panel_height()),
            (view.get_eq_profile_dialog_y(), view.get_eq_profile_dialog_height()),
        ] {
            assert!((y - top).abs() < 0.1);
            assert!((y + h - (height - 8.)).abs() < 0.1);
        }
    }
    view.set_song_font_size(40.);
    slint::platform::update_timers_and_animations();
    let _ = view.window().take_snapshot().unwrap();
    assert_eq!(view.get_eq_panel_width(), 1120.);
    view.window().set_size(slint::LogicalSize::new(624., 441.));
    slint::platform::update_timers_and_animations();
    let _ = view.window().take_snapshot().unwrap();
    assert_eq!(view.get_eq_panel_width(), 552.);
    view.hide().unwrap();
}

#[test]
fn movement_choices_and_split_clock_are_explicit_bounded_and_session_derived() {
    let view = isolated_component();
    view.set_ready(true);
    for choice in 0..4 {
        view.invoke_choose_motion_speed(choice);
        assert_eq!(view.get_motion_speed_index(), choice);
    }
    view.invoke_choose_motion_speed(4);
    assert_eq!(view.get_motion_speed_index(), 3);
    let mut snapshot = ApplicationSnapshot {
        state: ApplicationState::Ready,
        sample_rate: 48000,
        playing: Some(TrackId::new(1).unwrap()),
        duration_frames: None,
        ..ApplicationSnapshot::default()
    };
    present_time(&view, &snapshot);
    assert_eq!(view.get_elapsed_label(), "0:00");
    assert_eq!(view.get_duration_label(), "Duration unknown");
    assert!(!view.get_can_seek());
    snapshot.duration_frames = Some(0);
    present_time(&view, &snapshot);
    assert_eq!(view.get_duration_label(), "0:00");
    snapshot.duration_frames = Some(48000 * 3600);
    present_time(&view, &snapshot);
    assert_eq!(view.get_duration_label(), "60:00");
}

#[test]
fn workspace_settings_categories_thresholds_and_saved_sidebar_project_before_show() {
    use kouphonic::settings::PresentationSettings;
    let view = isolated_component();
    register_preferences(&view);
    view.set_ready(true);
    for expanded in [false, true] {
        let mut prefs = PresentationSettings {
            sidebar_expanded: expanded,
            ..Default::default()
        };
        prefs.fonts.large = 40;
        prefs.fonts.regular = 24;
        prefs.fonts.sidebar = 40;
        prefs.fonts.current_lyric = 64;
        prefs.fonts.other_lyrics = 12;
        project_presentation(&view, prefs);
        view.invoke_update_rail(1800.0);
        assert_eq!(view.get_rail_expanded(), expanded);
        assert_eq!(view.get_song_font_size(), f32::from(prefs.fonts.sidebar));
        assert_eq!(read_presentation(&view), prefs);
    }
    let before = read_presentation(&view).workspace;
    view.invoke_threshold_edited(0, "NaN".into());
    assert_eq!(read_presentation(&view).workspace, before);
    assert!(!view.get_preference_warning().is_empty());
    view.invoke_threshold_edited(1, "1100.5".into());
    assert_eq!(read_presentation(&view).workspace, before);
    view.invoke_threshold_edited(1, "1100".into());
    assert_eq!(read_presentation(&view).workspace.landscape_width, 1100);
    assert!(view.get_preference_warning().is_empty());
}
#[test]
fn workspace_settings_cumulative_geometry_all_families_and_persistent_inactive_cuts() {
    let view = isolated_component();
    register_preferences(&view);
    view.set_ready(true);
    view.set_rail_choice(0);
    view.show().unwrap();
    for (width, height, mode) in [(1000.0, 700.0, 0), (1280.0, 800.0, 1), (1800.0, 800.0, 2)] {
        view.window()
            .set_size(slint::LogicalSize::new(width, height));
        for focus in [false, true] {
            view.set_artwork_focus(focus);
            slint::platform::update_timers_and_animations();
            assert_eq!(view.get_workspace_mode(), mode);
            let scene = view.get_target_scene();
            let panel_width = width - view.get_workspace_x();
            let panel_height = height - view.get_workspace_y() - view.get_dock_height();
            for r in [
                &scene.library,
                &scene.lyrics,
                &scene.artwork,
                &scene.information,
                &scene.queue,
            ] {
                assert!(r.width >= 0.0 && r.height >= 0.0);
                assert!(r.x >= 0.0 && r.y >= 0.0);
                assert!(r.x + r.width <= panel_width + 0.1, "{:?}", r);
                assert!(r.y + r.height <= panel_height + 0.1, "{:?}", r);
            }
            assert_eq!(view.get_active_dividers().row_count(), 3);
            if mode == 2 {
                let w = panel_width - 24.0;
                assert!((scene.artwork.x - (12.0 + w * 0.35 + 4.0)).abs() < 0.1);
                assert!((scene.artwork.width - (w * 0.30 - 8.0)).abs() < 0.1);
                assert!((scene.information.width - (w * 0.15 - 8.0)).abs() < 0.1);
            }
        }
    }
    for i in 0..13 {
        let old = read_presentation(&view).workspace;
        let value = (old.ratios[i] + 0.01) as f32;
        view.invoke_ratio_edited(i as i32, value);
        let new = read_presentation(&view).workspace;
        assert!((new.ratios[i] - value as f64).abs() < 1e-6);
        for j in 0..13 {
            if i != j {
                assert_eq!(new.ratios[j], old.ratios[j]);
            }
        }
        view.window()
            .set_size(slint::LogicalSize::new(1000.0, 700.0));
        view.set_artwork_focus(false);
        view.window()
            .set_size(slint::LogicalSize::new(1800.0, 800.0));
        assert_eq!(read_presentation(&view).workspace, new);
    }
    view.hide().unwrap();
}
#[test]
fn workspace_settings_real_divider_drag_escape_keyboard_and_context_cancellation() {
    use super::tests::key;
    use slint::platform::{Key, PointerEventButton, WindowEvent};
    let view = isolated_component();
    register_preferences(&view);
    view.set_ready(true);
    view.set_rail_choice(0);
    view.show().unwrap();
    view.window()
        .set_size(slint::LogicalSize::new(1000.0, 700.0));
    let _ = view.window().take_snapshot().unwrap();
    slint::platform::update_timers_and_animations();
    let seam = view.get_active_dividers().row_data(0).unwrap();
    assert_eq!(seam.key, 6);
    let point = slint::LogicalPosition::new(
        view.get_workspace_x() + seam.rect.x + 4.0,
        view.get_workspace_y() + 80.0,
    );
    let initial = read_presentation(&view).workspace.ratios[6];
    view.window().dispatch_event(WindowEvent::PointerPressed {
        position: point,
        button: PointerEventButton::Left,
    });
    view.window().dispatch_event(WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(point.x + 60.0, point.y),
    });
    assert!(view.get_divider_dragging());
    assert!(read_presentation(&view).workspace.ratios[6] < initial); // Portrait right width is inverted.
    key(&view, Key::Escape);
    assert!(!view.get_divider_dragging());
    assert_eq!(read_presentation(&view).workspace.ratios[6], initial);
    view.window().dispatch_event(WindowEvent::PointerReleased {
        position: point,
        button: PointerEventButton::Left,
    });
    key(&view, Key::RightArrow);
    assert!(read_presentation(&view).workspace.ratios[6] < initial);
    // A mode change retires a held pointer; later movement cannot edit the new seam.
    view.window().dispatch_event(WindowEvent::PointerPressed {
        position: point,
        button: PointerEventButton::Left,
    });
    view.window()
        .set_size(slint::LogicalSize::new(1800.0, 800.0));
    let stable = read_presentation(&view).workspace;
    view.window().dispatch_event(WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(point.x + 200.0, point.y),
    });
    assert_eq!(read_presentation(&view).workspace, stable);
    view.window().dispatch_event(WindowEvent::PointerReleased {
        position: point,
        button: PointerEventButton::Left,
    });
    view.hide().unwrap();
}

#[test]
fn workspace_settings_font_extremes_render_and_keep_compact_rail_and_table_bounds() {
    use kouphonic::settings::{FontSettings, PresentationSettings};
    let view = isolated_component();
    register_preferences(&view);
    configure_window_palette(&view);
    view.set_ready(true);
    view.show().unwrap();
    for (label, fonts) in [
        (
            "minimum",
            FontSettings {
                large: 10,
                regular: 10,
                sidebar: 10,
                current_lyric: 12,
                other_lyrics: 12,
            },
        ),
        ("default", FontSettings::default()),
        (
            "maximum",
            FontSettings {
                large: 40,
                regular: 40,
                sidebar: 40,
                current_lyric: 64,
                other_lyrics: 64,
            },
        ),
    ] {
        for scale in [1.0, 1.25, 2.0] {
            view.window()
                .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged {
                    scale_factor: scale,
                });
            view.window().set_size(slint::PhysicalSize::new(
                (1000.0 * scale) as u32,
                (900.0 * scale) as u32,
            ));
            project_presentation(
                &view,
                PresentationSettings {
                    fonts,
                    sidebar_expanded: true,
                    ..Default::default()
                },
            );
            for (section, focus, suffix) in [
                (0, false, "songs"),
                (0, true, "lyrics"),
                (2, false, "settings"),
            ] {
                view.set_section(section);
                view.set_artwork_focus(focus);
                slint::platform::update_timers_and_animations();
                let image = view.window().take_snapshot().unwrap();
                assert!(image.width() > 0 && image.height() > 0);
                assert!(view.get_song_row_height() > fonts.regular as f32);
                assert!(view.get_dock_height() >= 116.0);
                assert_eq!(read_presentation(&view).fonts, fonts);
                if let Some(folder) = std::env::var_os("KOUPHONIC_UI_QA_DIR") {
                    use std::io::Write;
                    let folder = std::path::PathBuf::from(folder);
                    assert!(
                        folder.is_absolute()
                            && folder.starts_with(
                                std::env::current_dir().unwrap().join("dev/artifacts")
                            )
                    );
                    let file = std::fs::File::create_new(
                        folder.join(format!("{label}-{scale}-{suffix}.ppm")),
                    )
                    .unwrap();
                    let mut file = std::io::BufWriter::new(file);
                    write!(file, "P6\n{} {}\n255\n", image.width(), image.height()).unwrap();
                    for pixel in image.as_slice() {
                        file.write_all(&[pixel.r, pixel.g, pixel.b]).unwrap();
                    }
                    file.flush().unwrap();
                }
            }
        }
    }
    view.hide().unwrap();
}

slint::slint! {
    import { MovementSelector } from "movement_selector.slint";
    export component MovementTestWindow inherits Window {
        width: 300px; height: 60px;
        in property <bool> enabled: true;
        in property <int> index;
        out property <string> value: selector.committed-value;
        callback requested(int);
        public function focus-selector() { selector.focus-control(); }
        public function request-index(index: int) { selector.request-index(index); }
        public function open() { selector.show-choices(); }
        selector := MovementSelector { current-index: root.index; enabled: root.enabled; requested(index) => { root.requested(index); } }
    }
}
#[test]
fn workspace_settings_movement_dropdown_four_choices_guards_and_real_keyboard() {
    let _backend = isolated_component();
    let view = MovementTestWindow::new().unwrap();
    let requests = Rc::new(RefCell::new(Vec::new()));
    let record = requests.clone();
    view.on_requested(move |index| record.borrow_mut().push(index));
    for (index, label) in ["Normal", "Fast", "Very Fast", "Disabled"]
        .iter()
        .enumerate()
    {
        view.invoke_request_index(index as i32);
        view.set_index(index as i32);
        assert_eq!(view.get_value(), *label);
    }
    requests.borrow_mut().clear();
    view.invoke_request_index(4);
    view.invoke_request_index(-1);
    assert!(requests.borrow().is_empty());
    view.set_index(0);
    slint::platform::update_timers_and_animations();
    view.show().unwrap();
    view.invoke_focus_selector();
    let key = |key: slint::platform::Key| {
        view.window()
            .dispatch_event(slint::platform::WindowEvent::KeyPressed { text: key.into() });
        view.window()
            .dispatch_event(slint::platform::WindowEvent::KeyReleased { text: key.into() });
    };
    key(slint::platform::Key::DownArrow);
    assert_eq!(*requests.borrow(), vec![1]);
    view.invoke_open();
    key(slint::platform::Key::Escape);
    view.set_enabled(false);
    view.invoke_request_index(2);
    assert_eq!(*requests.borrow(), vec![1]);
    view.hide().unwrap();
}

include!("../dev/tests/workspace_source_independent_ui.rs");

#[test]
fn ui_library_layout_sidebar_measurements() {
    let view = isolated_component();
    view.set_motion_speed_index(3);
    view.show().unwrap();
    for scale in [1., 1.25, 2.] {
        view.window()
            .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged {
                scale_factor: scale,
            });
        for (width, height) in [(624., 441.), (1000., 700.)] {
            view.window().set_size(slint::PhysicalSize::new(
                (width * scale) as u32,
                (height * scale) as u32,
            ));
            for font in [10, 14, 40] {
                view.set_song_font_size(font as f32);
                for expanded in [false, true] {
                    view.set_rail_choice(i32::from(expanded));
                    slint::platform::update_timers_and_animations();
                    view.set_shown_scene(view.get_target_scene());
                    let _ = view.window().take_snapshot().unwrap();
                    let rail = view.get_workspace_x();
                    let icon = 20. * font as f32 / 14.;
                    let scrollbar = view.get_sidebar_scrollbar_width();
                    let expected = if expanded {
                        (view.get_sidebar_label_width() + icon + 22.).max(40.)
                    } else {
                        (icon + 16.).max(40.)
                    } + scrollbar;
                    assert!((rail - expected).abs() < 0.6);
                    assert!((view.get_target_scene().rail - rail).abs() < 0.6);
                    for rect in view.get_sidebar_controls().iter() {
                        assert!(rect.width >= 32. - 0.6 && rect.height >= 32. - 0.6);
                        assert!(rect.x >= 3.5 && rect.x + rect.width <= rail - scrollbar - 3.5, "control={rect:?}, rail={rail}, scrollbar={scrollbar}, scale={scale}, font={font}");
                    }
                    println!(
                        "SIDEBAR font={font} expanded={expanded} client={width}x{height} scale={scale} target={} actual={rail} label={} scrollbar={scrollbar}",
                        view.get_target_scene().rail,
                        view.get_sidebar_label_width()
                    );
                }
            }
        }
    }
    view.hide().unwrap();
}

#[path = "../dev/tests/ui_library_layout_20261025.rs"]
mod library_layout;
