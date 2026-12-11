//! GPL-3.0-only. Generated software components only; no native app or device.
use super::tests::{isolated_component, key};
use super::*;

fn settle(view: &MainWindow) {
    for _ in 0..3 {
        slint::platform::update_timers_and_animations();
        let _ = view.window().take_snapshot().unwrap();
    }
}
fn export(view: &MainWindow, name: &str) {
    if let Some(directory) = std::env::var_os("KOUPHONIC_SETTINGS_SNAPSHOT_DIR") {
        use std::io::Write;
        let image = view.window().take_snapshot().unwrap();
        let path = std::path::PathBuf::from(directory).join(format!("{name}.ppm"));
        let mut file = std::fs::File::create_new(path).unwrap();
        write!(file, "P6\n{} {}\n255\n", image.width(), image.height()).unwrap();
        for pixel in image.as_slice() {
            file.write_all(&[pixel.r, pixel.g, pixel.b]).unwrap();
        }
    }
}

#[test]
fn color_theme_accessible_actions_retire_while_equalizer_is_open() {
    use slint::private_unstable_api::re_exports::{
        AccessibilityAction, AccessibleStringProperty, ItemRc, WindowInner,
    };
    fn find(root: ItemRc, label: &str) -> ItemRc {
        let mut pending = vec![root];
        while let Some(item) = pending.pop() {
            if item.accessible_string_property(AccessibleStringProperty::Label).as_deref()
                == Some(label)
            {
                return item;
            }
            let mut child = item.first_child();
            while let Some(item) = child {
                child = item.next_sibling();
                pending.push(item);
            }
        }
        panic!("Missing accessible control {label}");
    }

    let view = isolated_component();
    view.set_ready(true);
    view.set_section(2);
    view.set_settings_category(2);
    view.set_motion_speed_index(3);
    view.show().unwrap();
    view.window().set_size(slint::LogicalSize::new(624., 441.));
    settle(&view);
    let window = WindowInner::from_pub(view.window());
    let selector = find(ItemRc::new_root(window.component()), "Color theme");
    assert_eq!(selector.accessible_role(), i_slint_core::items::AccessibleRole::Button);
    selector.accessible_action(&AccessibilityAction::Default);
    settle(&view);
    let dark_option = {
        let popups = window.active_popups();
        assert_eq!(popups.len(), 1);
        find(ItemRc::new_root(popups[0].component.clone()), "Dark")
    };

    view.set_eq_visible(true);
    // Dispatch the already-cached action before Slint processes the popup close.
    dark_option.accessible_action(&AccessibilityAction::Default);
    assert_eq!(view.get_color_theme_index(), 0);
    settle(&view);
    assert_eq!(
        selector.accessible_string_property(AccessibleStringProperty::Enabled).as_deref(),
        Some("false")
    );
    selector.accessible_action(&AccessibilityAction::Default);
    settle(&view);
    assert!(window.active_popups().is_empty());

    view.set_eq_visible(false);
    settle(&view);
    assert_eq!(
        selector.accessible_string_property(AccessibleStringProperty::Expandable).as_deref(),
        Some("false")
    );
    assert_eq!(
        selector.accessible_string_property(AccessibleStringProperty::ReadOnly).as_deref(),
        Some("true")
    );
    selector.accessible_action(&AccessibilityAction::Default);
    settle(&view);
    let dark_option = {
        let popups = window.active_popups();
        assert_eq!(popups.len(), 1);
        find(ItemRc::new_root(popups[0].component.clone()), "Dark")
    };
    dark_option.accessible_action(&AccessibilityAction::Default);
    assert_eq!(view.get_color_theme_index(), 2);
    assert!(window.active_popups().is_empty());
    settle(&view);
    assert_eq!(
        selector.accessible_string_property(AccessibleStringProperty::Value).as_deref(),
        Some("Dark")
    );

    view.invoke_focus_settings_field(7);
    settle(&view);
    key(&view, slint::platform::Key::Space);
    settle(&view);
    assert_eq!(window.active_popups().len(), 1);
    key(&view, slint::platform::Key::Tab);
    settle(&view);
    assert!(window.active_popups().is_empty());
    assert_eq!(view.get_settings_focused_field(), 0);

    view.set_song_font_size(40.);
    view.set_rail_choice(1);
    settle(&view);
    let short_value_height = selector.geometry().size.height;
    view.set_color_theme_index(0);
    settle(&view);
    assert!(
        selector.geometry().size.height > short_value_height,
        "the full system theme label should wrap at the minimum window width"
    );
    view.hide().unwrap();
}

#[test]
fn settings_ux_categories_retain_pending_values_and_per_category_offsets() {
    let view = isolated_component();
    configure_window_palette(&view);
    view.set_ready(true);
    view.set_section(2);
    view.show().unwrap();
    view.window().set_size(slint::LogicalSize::new(1000., 700.));
    settle(&view);
    assert_eq!(view.get_settings_category(), 0);
    view.invoke_choose_settings_category(1);
    settle(&view);
    view.set_audio_rate("96000".into());
    view.set_audio_saving(true);
    view.invoke_scroll_section(150.);
    settle(&view);
    let offset = view.get_settings_scroll_y();
    assert!(offset < -100.);
    view.invoke_choose_settings_category(1);
    settle(&view);
    assert_eq!(view.get_settings_scroll_y(), offset);
    for category in [0, 2, 3, 4, 5, 1] {
        view.invoke_choose_settings_category(category);
        settle(&view);
        assert_eq!(view.get_settings_category(), category);
    }
    assert_eq!(view.get_audio_rate(), "96000");
    assert!(view.get_audio_saving());
    assert!(
        (view.get_settings_scroll_y() - offset).abs() <= 1.,
        "restored {} vs {offset}",
        view.get_settings_scroll_y()
    );
    view.set_section(0);
    settle(&view);
    view.invoke_scroll_section(0.);
    view.set_section(2);
    settle(&view);
    assert!(
        (view.get_settings_scroll_y() - offset).abs() <= 1.,
        "returning from Songs restores Settings"
    );
    view.invoke_choose_settings_category(99);
    assert_eq!(view.get_settings_category(), 1);
    view.set_metadata_dialog_open(true);
    view.invoke_choose_settings_category(0);
    assert_eq!(view.get_settings_category(), 1);
    view.hide().unwrap();
}
#[test]
fn settings_ux_focus_reveals_only_clipped_bounds_and_manual_scroll_stays() {
    let view = isolated_component();
    configure_window_palette(&view);
    view.set_ready(true);
    view.set_section(2);
    view.set_audio_exclusive(true);
    view.set_audio_fixed(true);
    view.show().unwrap();
    view.window().set_size(slint::LogicalSize::new(1000., 700.));
    view.invoke_choose_settings_category(1);
    settle(&view);
    view.invoke_focus_settings_rate();
    settle(&view);
    let y = view.get_settings_rate_y();
    let h = view.get_settings_rate_height();
    let top = view.get_settings_visible_top();
    let height = view.get_settings_visible_height();
    assert!(
        y >= top - 1. && y + h <= top + height + 1.,
        "rate {y}+{h}; viewport {top}+{height}"
    );
    let offset = view.get_settings_scroll_y();
    use slint::platform::{PointerEventButton, WindowEvent};
    let point = slint::LogicalPosition::new(view.get_settings_rate_x() + 20., y + h / 2.);
    view.window().dispatch_event(WindowEvent::PointerPressed {
        position: point,
        button: PointerEventButton::Left,
    });
    view.window().dispatch_event(WindowEvent::PointerReleased {
        position: point,
        button: PointerEventButton::Left,
    });
    settle(&view);
    assert_eq!(
        view.get_settings_scroll_y(),
        offset,
        "clicking a visible rate must not align it to the top"
    );
    view.invoke_reveal_settings(y, h);
    settle(&view);
    assert_eq!(view.get_settings_scroll_y(), offset);
    view.invoke_reveal_settings(top + 30., h);
    settle(&view);
    assert_eq!(view.get_settings_scroll_y(), offset);
    view.invoke_reveal_settings(top - 12., h);
    settle(&view);
    assert!((view.get_settings_scroll_y() - (offset + 12.).min(0.)).abs() < 1.);
    let offset = view.get_settings_scroll_y();
    view.invoke_reveal_settings(top + height - 10., 30.);
    settle(&view);
    assert!((view.get_settings_scroll_y() - offset + 20.).abs() < 1.);
    view.invoke_scroll_section(100.);
    settle(&view);
    let manual = view.get_settings_scroll_y();
    settle(&view);
    assert_eq!(view.get_settings_scroll_y(), manual);
    view.hide().unwrap();
}
#[test]
fn settings_ux_geometry_and_reference_snapshots_narrow_wide_max_fonts() {
    let view = isolated_component();
    configure_window_palette(&view);
    view.set_ready(true);
    view.set_section(2);
    view.show().unwrap();
    for (font, width, height, rail) in [
        (14, 624., 441., false),
        (14, 1000., 700., true),
        (14, 1600., 900., false),
        (40, 624., 441., true),
        (40, 1000., 700., false),
    ] {
        view.set_song_font_size(font as f32);
        view.set_large_font_size(if font == 40 { 40 } else { 20 });
        view.set_rail_choice(i32::from(rail));
        view.window()
            .set_size(slint::LogicalSize::new(width, height));
        for category in 0..6 {
            view.invoke_choose_settings_category(category);
            view.invoke_scroll_section(0.);
            settle(&view);
            assert!(
                view.get_settings_content_width() > 100.
                    && view.get_settings_content_width() <= 920.
            );
            assert!(
                view.get_settings_visible_height() > 40.,
                "font {font} {width} category {category}: {}",
                view.get_settings_visible_height()
            );
            if category == 2 {
                assert!(view.get_settings_font_widths_equal());
                assert!(view.get_settings_font_field_width() <= 160.);
            }
            if category == 3 {
                assert!(
                    (view.get_settings_transition_aspect_width()
                        - view.get_settings_transition_width_width())
                    .abs()
                        < 1.
                );
            }
            export(&view, &format!("category-{category}-{font}-{width}-{rail}"));
        }
    }
    view.hide().unwrap();
}
#[test]
fn settings_ux_modal_return_escape_and_outside_click_do_not_commit_or_dismiss() {
    let view = isolated_component();
    configure_window_palette(&view);
    view.set_ready(true);
    view.set_section(2);
    view.show().unwrap();
    view.window().set_size(slint::LogicalSize::new(1000., 700.));
    settle(&view);
    let commits = Rc::new(Cell::new(0));
    let count = commits.clone();
    view.on_metadata_commit(move || count.set(count.get() + 1));
    let weak = view.as_weak();
    view.on_metadata_text_edited(move |text| {
        weak.upgrade().unwrap().set_metadata_dialog_text(text)
    });
    view.set_metadata_dialog_text("Vorbis:ARTIST".into());
    view.set_metadata_dialog_open(true);
    settle(&view);
    key(&view, slint::platform::Key::Return);
    settle(&view);
    assert!(view.get_metadata_dialog_text().contains('\n'));
    assert_eq!(commits.get(), 0);
    let text = view.get_metadata_dialog_text();
    key(&view, slint::platform::Key::Escape);
    settle(&view);
    assert!(view.get_metadata_dialog_open());
    assert_eq!(view.get_metadata_dialog_text(), text);
    assert!(view.get_settings_dialog_text_focused());
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed {
            text: slint::platform::Key::Shift.into(),
        });
    key(&view, slint::platform::Key::Tab);
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyReleased {
            text: slint::platform::Key::Shift.into(),
        });
    settle(&view);
    assert!(view.get_settings_dialog_cancel_focused());
    key(&view, slint::platform::Key::Tab);
    settle(&view);
    assert!(view.get_settings_dialog_text_focused());
    use slint::platform::{PointerEventButton, WindowEvent};
    view.window().dispatch_event(WindowEvent::PointerPressed {
        position: slint::LogicalPosition::new(2., 2.),
        button: PointerEventButton::Left,
    });
    view.window().dispatch_event(WindowEvent::PointerReleased {
        position: slint::LogicalPosition::new(2., 2.),
        button: PointerEventButton::Left,
    });
    settle(&view);
    assert!(view.get_metadata_dialog_open());
    assert_eq!(commits.get(), 0);
    export(&view, "metadata-popup");
    view.hide().unwrap();
}

#[test]
fn settings_ux_keyboard_forward_reverse_reaches_offscreen_controls_at_max_fonts() {
    let view = isolated_component();
    configure_window_palette(&view);
    view.set_ready(true);
    view.set_section(2);
    view.set_audio_exclusive(true);
    view.set_audio_fixed(true);
    view.set_song_font_size(40.);
    view.set_large_font_size(40);
    view.set_rail_choice(1);
    view.show().unwrap();
    view.window().set_size(slint::LogicalSize::new(624., 441.));
    settle(&view);
    view.invoke_focus_settings_category_index(0);
    settle(&view);
    for expected in 1..6 {
        key(&view, slint::platform::Key::Tab);
        settle(&view);
        assert_eq!(
            view.get_settings_focused_category(),
            expected,
            "offscreen category must be revealed before focus"
        );
    }
    for (category, order) in [
        (1, &[0, 1, 2, 3, 4, 5][..]),
        (2, &[7, 0, 1, 2, 3, 4, 5, 6][..]),
        (3, &[0, 1, 2, 3, 4][..]),
    ] {
        view.invoke_choose_settings_category(category);
        settle(&view);
        view.invoke_focus_settings_field(order[0]);
        settle(&view);
        assert_eq!(view.get_settings_focused_field(), order[0], "category {category}");
        for &expected in &order[1..] {
            key(&view, slint::platform::Key::Tab);
            settle(&view);
            assert_eq!(
                view.get_settings_focused_field(),
                expected,
                "category {category} forward"
            );
        }
        view.window()
            .dispatch_event(slint::platform::WindowEvent::KeyPressed {
                text: slint::platform::Key::Shift.into(),
            });
        for &expected in order[..order.len() - 1].iter().rev() {
            key(&view, slint::platform::Key::Tab);
            settle(&view);
            assert_eq!(
                view.get_settings_focused_field(),
                expected,
                "category {category} reverse"
            );
        }
        view.window()
            .dispatch_event(slint::platform::WindowEvent::KeyReleased {
                text: slint::platform::Key::Shift.into(),
            });
        export(&view, &format!("keyboard-category-{category}-40-624"));
    }
    view.hide().unwrap();
}

#[test]
fn settings_ux_checkbox_space_submits_one_desired_value_and_projection_is_passive() {
    let view = isolated_component();
    configure_window_palette(&view);
    view.set_ready(true);
    view.set_section(2);
    let events = Rc::new(RefCell::new(Vec::new()));
    let output = events.clone();
    let weak = view.as_weak();
    view.on_audio_edit(move |field, text| {
        output.borrow_mut().push((field, text.to_string()));
        let view = weak.upgrade().unwrap();
        match field {
            1 => view.set_audio_force_f64(text == "1"),
            2 => view.set_audio_include_lfe(text == "1"),
            _ => {}
        }
    });
    view.show().unwrap();
    view.window().set_size(slint::LogicalSize::new(1000., 700.));
    view.invoke_choose_settings_category(1);
    settle(&view);
    for field in [1, 2] {
        view.invoke_focus_settings_field(field);
        settle(&view);
        key(&view, slint::platform::Key::Space);
        settle(&view);
        key(&view, slint::platform::Key::Space);
        settle(&view);
    }
    assert_eq!(
        *events.borrow(),
        vec![
            (1, "1".into()),
            (1, "0".into()),
            (2, "1".into()),
            (2, "0".into())
        ]
    );
    view.set_audio_force_f64(true);
    view.set_audio_include_lfe(true);
    settle(&view);
    assert_eq!(events.borrow().len(), 4);
    view.hide().unwrap();
}

#[test]
fn settings_ux_modal_footer_and_focus_return_fit_narrow_wide_and_max_fonts() {
    use slint::private_unstable_api::re_exports::{AccessibleStringProperty, ItemRc, WindowInner};
    fn visible_control(view: &MainWindow, label: &str) -> ItemRc {
        let mut items = vec![ItemRc::new_root(WindowInner::from_pub(view.window()).component())];
        while let Some(item) = items.pop() {
            if item.is_visible()
                && item.accessible_string_property(AccessibleStringProperty::Label).as_deref() == Some(label)
            {
                return item;
            }
            let mut child = item.first_child();
            while let Some(item) = child {
                child = item.next_sibling();
                items.push(item);
            }
        }
        panic!("Missing visible control {label}");
    }
    let view = isolated_component();
    configure_window_palette(&view);
    view.set_ready(true);
    view.set_section(2);
    view.set_motion_speed_index(3);
    let weak = view.as_weak();
    view.on_field_add(move || {
        let view = weak.unwrap();
        view.set_field_adding(true);
        view.set_field_popup(true);
    });
    let weak = view.as_weak();
    view.on_field_cancel(move || {
        let view = weak.unwrap();
        view.set_field_popup(false);
        view.invoke_focus_field_add();
    });
    view.show().unwrap();
    for (font, w, h) in [(40, 624., 441.), (40, 1000., 700.), (14, 1600., 900.)] {
        view.set_song_font_size(font as f32);
        view.set_large_font_size(if font == 40 { 40 } else { 20 });
        view.set_rail_choice(1);
        view.window().set_size(slint::LogicalSize::new(w, h));
        settle(&view);
        view.invoke_focus_field_add();
        settle(&view);
        key(&view, slint::platform::Key::Return);
        settle(&view);
        assert!(view.get_field_popup());
        let close = visible_control(&view, "Close");
        let origin = close.map_to_window(Default::default());
        let size = close.geometry().size;
        assert!(
            origin.y >= 16. && size.height >= 32. && origin.y + size.height <= h - 7.5,
            "Close geometry {origin:?} / {size:?} in {w}x{h}, font {font}"
        );
        export(&view, &format!("metadata-popup-{font}-{w}"));
        key(&view, slint::platform::Key::Escape);
        settle(&view);
        assert!(!view.get_field_popup());
        key(&view, slint::platform::Key::Return);
        settle(&view);
        assert!(view.get_field_popup(), "focus returns to Add field");
        key(&view, slint::platform::Key::Escape);
        settle(&view);
    }
    view.hide().unwrap();
}

#[test]
fn settings_ux_library_tab_skips_disabled_controls_in_both_directions_and_dock_boundary() {
    let view = isolated_component();
    configure_window_palette(&view);
    view.set_ready(true);
    view.set_section(2);
    view.show().unwrap();
    view.window().set_size(slint::LogicalSize::new(1000., 700.));
    settle(&view);
    let add = Rc::new(Cell::new(0));
    let accepted = add.clone();
    view.on_field_add(move || accepted.set(accepted.get() + 1));
    for importing in [false, true] {
        view.set_import_active(importing);
        view.invoke_focus_settings_field(if importing { 2 } else { 0 });
        settle(&view);
        if importing {
            view.invoke_focus_settings_field(0);
            view.invoke_focus_settings_field(1);
            assert_eq!(view.get_settings_focused_field(), 2);
        } else {
            key(&view, slint::platform::Key::Tab);
            settle(&view);
            assert_eq!(view.get_settings_focused_field(), 1);
        }
        key(&view, slint::platform::Key::Tab);
        settle(&view);
        key(&view, slint::platform::Key::Return);
        assert_eq!(add.get(), if importing { 2 } else { 1 });
        view.invoke_focus_settings_last();
        settle(&view);
        assert_eq!(view.get_settings_focused_field(), 23);
        key(&view, slint::platform::Key::Tab);
        settle(&view);
        assert!(
            view.get_settings_first_dock_focused(),
            "last Library field exits to the dock"
        );
        view.window()
            .dispatch_event(slint::platform::WindowEvent::KeyPressed {
                text: slint::platform::Key::Shift.into(),
            });
        key(&view, slint::platform::Key::Tab);
        settle(&view);
        assert_eq!(view.get_settings_focused_field(), 23);
        view.invoke_focus_settings_field(if importing { 2 } else { 1 });
        if !importing {
            key(&view, slint::platform::Key::Tab);
            settle(&view);
            assert_eq!(view.get_settings_focused_field(), 0);
        }
        key(&view, slint::platform::Key::Tab);
        settle(&view);
        assert_eq!(view.get_settings_focused_category(), 0);
        view.window()
            .dispatch_event(slint::platform::WindowEvent::KeyReleased {
                text: slint::platform::Key::Shift.into(),
            });
    }
    view.hide().unwrap();
}

#[test]
fn settings_ux_category_and_section_changes_retire_hidden_field_focus_and_input() {
    let view = isolated_component();
    configure_window_palette(&view);
    view.set_ready(true);
    view.set_section(2);
    view.show().unwrap();
    view.window().set_size(slint::LogicalSize::new(624., 441.));
    let edits = Rc::new(Cell::new(0));
    let count = edits.clone();
    view.on_audio_edit(move |_, _| count.set(count.get() + 1));
    view.invoke_choose_settings_category(1);
    settle(&view);
    view.invoke_focus_settings_field(1);
    settle(&view);
    assert_eq!(view.get_settings_focused_owner(), 1);
    view.invoke_choose_settings_category(2);
    settle(&view);
    assert_eq!(view.get_settings_focused_owner(), -1);
    assert_eq!(view.get_settings_focused_category(), 2);
    key(&view, slint::platform::Key::Space);
    settle(&view);
    assert_eq!(edits.get(), 0);
    view.invoke_focus_settings_field(0);
    settle(&view);
    assert_eq!(view.get_settings_focused_owner(), 2);
    view.invoke_choose_settings_category(1);
    settle(&view);
    view.invoke_focus_settings_field(1);
    settle(&view);
    view.set_section(0);
    settle(&view);
    assert_eq!(view.get_settings_focused_owner(), -1);
    key(&view, slint::platform::Key::Space);
    settle(&view);
    assert_eq!(edits.get(), 0);
    view.set_section(2);
    settle(&view);
    assert_eq!(view.get_settings_focused_owner(), -1);
    assert_eq!(view.get_settings_focused_category(), 1);
    view.hide().unwrap();
}
