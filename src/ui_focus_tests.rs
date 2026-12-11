//! GPL-3.0-only. Dispatch actual Slint Tab events through the production route.
use super::tests::{assert_rendered_song_contained, isolated_component, key};
use super::*;
use kouphonic::page::PageBudget;

fn setup() -> (MainWindow, Rc<ContinuousModel>) {
    let view = isolated_component();
    configure_window_palette(&view);
    let model = Rc::new(ContinuousModel::new());
    let budget = PageBudget::new();
    let mut builder = budget.reserve().unwrap();
    for i in 0..128 {
        builder
            .push_projection_with_date(
                TrackId::new(i + 1).unwrap(),
                &format!("Focus {i} 音楽"),
                "Artist",
                "Album",
                "2026-10-10",
            )
            .unwrap();
    }
    model
        .update(
            1000,
            PageStamp::default(),
            &[builder.finish_at(PageStamp::default(), 0)],
            [0, 128],
        )
        .unwrap();
    view.set_rows(ModelRc::from(Rc::new(ContinuousListModel(model.clone()))));
    view.set_song_data(ModelRc::from(model.clone()));
    view.set_ready(true);
    view.set_can_play(true);
    view.set_rail_choice(1);
    view.show().unwrap();
    view.window().set_size(slint::LogicalSize::new(624., 441.));
    // This standalone layout fixture has no Coordinator to acknowledge a row
    // request. Supply the intended accepted selection through the root's normal
    // presentation property before testing its retention across focus traversal.
    view.set_selected_index(15);
    view.invoke_focus_songs();
    view.invoke_jump_song(15);
    (view, model)
}
fn tab(view: &MainWindow, reverse: bool) {
    if reverse {
        view.window()
            .dispatch_event(slint::platform::WindowEvent::KeyPressed {
                text: slint::platform::Key::Shift.into(),
            });
    }
    key(view, slint::platform::Key::Tab);
    if reverse {
        view.window()
            .dispatch_event(slint::platform::WindowEvent::KeyReleased {
                text: slint::platform::Key::Shift.into(),
            });
    }
    slint::platform::update_timers_and_animations();
    let _ = view.window().take_snapshot().unwrap();
}
fn assert_target(view: &MainWindow, expected: i32) {
    assert_eq!(view.get_focused_table_control(), expected);
    let left = view.invoke_table_control_left(expected) + view.get_song_scroll_x();
    let right = left + view.invoke_table_control_reveal_width(expected);
    assert!(
        left >= -1.,
        "control {expected} begins outside visible header: {left}"
    );
    assert!(
        right <= view.get_song_visible_width() + 1.,
        "control {expected} ends outside visible header: {right}"
    );
    assert_eq!(view.get_song_scroll_x(), view.get_song_header_offset());
}

#[test]
fn focus_r1_tab_cycles_after_date_keep_all_seven_controls_and_selection() {
    let (view, model) = setup();
    let identity = model.identity(15).unwrap();
    for rail in [1, 0, 1] {
        view.set_rail_choice(rail);
        for _ in 0..3 {
            view.invoke_focus_sort(3);
            assert_target(&view, 3);
            for expected in [4, 5, 6] {
                tab(&view, false);
                assert_target(&view, expected);
            }
            tab(&view, false);
            assert!(view.get_song_list_focused());
            assert_rendered_song_contained(&view);
            tab(&view, true);
            assert_target(&view, 6);
            for expected in [5, 4, 3, 2, 1, 0] {
                tab(&view, true);
                assert_target(&view, expected);
            }
            tab(&view, true);
            assert_eq!(view.get_focused_table_control(), -1);
            assert!(!view.get_song_list_focused());
            // Forward entry from the preceding rail control is an ordinary Tab.
            tab(&view, false);
            assert_target(&view, 0);
            for expected in [1, 2, 3, 4, 5, 6] {
                tab(&view, false);
                assert_target(&view, expected);
            }
            tab(&view, false);
            assert!(view.get_song_list_focused());
            tab(&view, false);
            assert!(!view.get_song_list_focused());
            assert_eq!(view.get_focused_table_control(), -1);
            view.invoke_focus_songs();
            assert_eq!(view.get_selected_index(), 15);
            assert_eq!(model.identity(15).unwrap(), identity);
            assert_rendered_song_contained(&view);
        }
    }
    view.hide().unwrap();
}

#[test]
fn focus_r1_oversized_columns_resize_and_grip_keys_keep_visible_targets() {
    let (view, model) = setup();
    let identity = model.identity(15).unwrap();
    for (title, artist, album) in [(126., 80., 80.), (2000., 80., 80.), (2000., 2000., 1500.)] {
        view.set_title_pixels(title);
        view.set_artist_pixels(artist);
        view.set_album_pixels(album);
        for (w, h) in [(624., 441.), (1000., 700.), (640., 480.)] {
            view.window().set_size(slint::LogicalSize::new(w, h));
            view.invoke_focus_sort(3);
            assert_target(&view, 3);
            for expected in [4, 5, 6] {
                tab(&view, false);
                assert_target(&view, expected);
                let before = match expected {
                    4 => view.get_title_pixels(),
                    5 => view.get_artist_pixels(),
                    _ => view.get_album_pixels(),
                };
                key(&view, slint::platform::Key::LeftArrow);
                let after = match expected {
                    4 => view.get_title_pixels(),
                    5 => view.get_artist_pixels(),
                    _ => view.get_album_pixels(),
                };
                assert_eq!(after, (before - 8.).max(48.));
                assert_target(&view, expected);
            }
            tab(&view, false);
            assert!(view.get_song_list_focused());
            assert_eq!(view.get_selected_index(), 15);
            assert_eq!(model.identity(15).unwrap(), identity);
            // An oversized cell may expose only padding at its far grip. Reveal
            // Title before the shared probe also requires visible title ink.
            view.invoke_scroll_songs_x(0.);
            assert_rendered_song_contained(&view);
            tab(&view, true);
            for expected in [5, 4, 3, 2, 1, 0] {
                tab(&view, true);
                assert_target(&view, expected);
            }
        }
    }
    view.hide().unwrap();
}

#[test]
fn focus_r1_disabled_sort_targets_and_other_views_keep_existing_policy() {
    let (view, _) = setup();
    view.invoke_focus_sort(3);
    view.set_sort_pending(true);
    tab(&view, false);
    assert_target(&view, 4);
    tab(&view, true);
    assert_eq!(view.get_focused_table_control(), -1);
    view.set_sort_pending(false);
    view.set_section(2);
    view.set_settings_category(0);
    assert!(!view.invoke_table_tab(false));
    view.set_section(2);
    assert!(!view.invoke_table_tab(true));
    view.set_section(0);
    view.set_closing(true);
    assert!(!view.invoke_table_tab(false));
    view.hide().unwrap();
}

#[test]
fn date_heading_reveal_uses_rendered_width_across_resize_font_and_scale() {
    let (view, model) = setup();
    let identity = model.identity(15).unwrap();
    let present = || {
        // Resolve layout and then service its finite changed-property callbacks.
        // No sleep, input replay or application poll is a geometry acknowledgment.
        let _ = view.window().take_snapshot().unwrap();
        slint::platform::update_timers_and_animations();
        let _ = view.window().take_snapshot().unwrap();
    };
    for (font, scale) in [(14., 1.), (40., 1.5)] {
        view.set_song_font_size(font);
        view.window().dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged {
            scale_factor: scale,
        });
        // The software adapter keeps physical buffer size separately from the
        // core's scale event. Match both before the first scaled snapshot.
        view.window().set_size(slint::LogicalSize::new(624., 441.));
        for (title, artist, album) in [(126., 80., 80.), (2000., 2000., 1500.)] {
            view.set_title_pixels(title);
            view.set_artist_pixels(artist);
            view.set_album_pixels(album);
            present();
            view.invoke_focus_sort(3);
            for (width, height) in [(624., 441.), (1000., 700.), (640., 480.), (624., 441.)] {
                // Keep Date focused: resize cannot rely on another FocusIn.
                view.window().set_size(slint::LogicalSize::new(width, height));
                present();
                let viewport = view.get_song_visible_width();
                let actual = view.get_song_date_width().min(viewport);
                assert!(viewport > 0. && actual > 0., "observe a laid-out heading");
                assert_eq!(view.invoke_table_control_reveal_width(3), actual,
                    "focus geometry must come from the rendered shared table");
                assert_target(&view, 3);
                let before = view.get_song_scroll_x();
                view.invoke_focus_sort(3);
                present();
                assert_eq!(view.get_song_scroll_x(), before,
                    "a visible heading must not scroll again on repeated focus");
                assert_eq!(view.get_selected_index(), 15);
                assert_eq!(model.identity(15).unwrap(), identity);
                println!("DATE_FOCUS font={font} scale={scale} size={width}x{height} rendered={} reveal={actual} viewport={viewport} offset={before}", view.get_song_date_width());
            }
        }
    }
    view.hide().unwrap();
}

#[test]
fn legacy_grip_accessibility_edits_current_owner_and_preserves_bounds_and_disabled_state() {
    use slint::private_unstable_api::re_exports::{
        AccessibilityAction as Action, AccessibleStringProperty as Property, ItemRc, WindowInner,
    };
    let (view, _) = setup();
    let _ = view.window().take_snapshot().unwrap();
    let mut pending = vec![ItemRc::new_root(WindowInner::from_pub(view.window()).component())];
    let grip = loop {
        let item = pending.pop().expect("actual Title grip accessibility node");
        if item.is_visible() && item.is_accessible()
            && item.accessible_string_property(Property::Label).as_deref() == Some("Resize Title column") {
            break item;
        }
        let mut child = item.first_child();
        while let Some(item) = child {
            child = item.next_sibling();
            pending.push(item);
        }
    };
    grip.accessible_action(&Action::Increment);
    assert_eq!(view.get_title_pixels(), 134.);
    view.set_title_pixels(1024.);
    assert_eq!(grip.accessible_string_property(Property::Value).unwrap().parse::<f32>().unwrap(), 1024.);
    grip.accessible_action(&Action::Decrement);
    assert_eq!(view.get_title_pixels(), 1016., "edit the current owner, not the previous grip-local value");
    view.set_title_pixels(48.);
    grip.accessible_action(&Action::Decrement);
    assert_eq!(view.get_title_pixels(), 48.);
    view.set_title_pixels(2000.);
    grip.accessible_action(&Action::Increment);
    assert_eq!(view.get_title_pixels(), 2000.);
    grip.accessible_action(&Action::SetValue("512".into()));
    assert_eq!(view.get_title_pixels(), 512.);
    view.set_ready(false);
    assert_eq!(grip.accessible_string_property(Property::Enabled).as_deref(), Some("false"));
    for action in [Action::Increment, Action::Decrement, Action::SetValue("256".into())] {
        grip.accessible_action(&action);
        assert_eq!(view.get_title_pixels(), 512., "cached disabled actions retain the owner projection");
    }
    view.hide().unwrap();
}
