//! GPL-3.0-only. Register under ui_workspace_tests after sequential root wiring.
//! Generated components/software rendering only; no physical app/audio endpoint.
use super::*;
use slint::{ComponentHandle, Model};

#[test]
fn shared_workspace_content_views_keep_support_rects_and_ratios() {
    let view = isolated_component();
    configure_window_palette(&view);
    view.set_ready(true);
    view.set_collection_motion(false);
    view.show().unwrap();
    let ratios = view.get_layout_ratios().iter().collect::<Vec<_>>();
    assert_eq!(ratios.len(), 13);
    for font in [14, 40] {
        view.set_song_font_size(font as f32);
        for expanded in [0, 1] {
            view.set_rail_choice(expanded);
            for (width, height) in [(624., 441.), (624., 1000.), (1400., 900.), (1800., 700.)] {
                view.window()
                    .set_size(slint::LogicalSize::new(width, height));
                view.invoke_navigate(0);
                slint::platform::update_timers_and_animations();
                view.set_shown_scene(view.get_target_scene());
                let _ = view.window().take_snapshot().unwrap();
                let baseline = view.get_displayed_scene();
                for section in [0, 1, 3, 4, 5] {
                    view.invoke_navigate(section);
                    slint::platform::update_timers_and_animations();
                    view.set_shown_scene(view.get_target_scene());
                    let _ = view.window().take_snapshot().unwrap();
                    slint::platform::update_timers_and_animations();
                    let _ = view.window().take_snapshot().unwrap();
                    let scene = view.get_displayed_scene();
                    assert!(view.get_content_view() && view.get_metadata_card_visible());
                    assert_eq!(
                        scene.queue, baseline.queue,
                        "queue {font}/{expanded}/{width}/{section}"
                    );
                    assert_eq!(
                        scene.information, baseline.information,
                        "information {font}/{expanded}/{width}/{section}"
                    );
                    assert_eq!(
                        scene.artwork, baseline.artwork,
                        "artwork {font}/{expanded}/{width}/{section}"
                    );
                    assert_eq!(scene.library, baseline.library);
                    assert_eq!(view.get_layout_ratios().iter().collect::<Vec<_>>(), ratios);
                    view.invoke_toggle_artwork();
                    slint::platform::update_timers_and_animations();
                    let _ = view.window().take_snapshot().unwrap();
                    assert_eq!(view.get_section(), section);
                    assert!(view.get_lyrics_visible() && !view.get_songs_visible());
                    let lyrics = view.get_displayed_scene();
                    if view.get_workspace_mode() == 0 {
                        assert!((lyrics.artwork.x - lyrics.lyrics.x).abs() < 0.6);
                        assert!((lyrics.queue.x - lyrics.information.x).abs() < 0.6);
                        assert!((lyrics.artwork.y - lyrics.queue.y).abs() < 0.6);
                        assert!((lyrics.artwork.width - lyrics.lyrics.width).abs() < 0.6);
                        assert!((lyrics.queue.width - lyrics.information.width).abs() < 0.6);
                        assert!(lyrics.lyrics.y >= lyrics.artwork.y + lyrics.artwork.height);
                    } else {
                        assert!(lyrics.artwork.x >= lyrics.lyrics.x + lyrics.lyrics.width);
                    }
                    assert!(lyrics.queue.x >= lyrics.artwork.x + lyrics.artwork.width);
                    if view.get_workspace_mode() != 2 {
                        assert!(lyrics.information.y >= lyrics.queue.y + lyrics.queue.height);
                    } else {
                        assert!(lyrics.queue.x >= lyrics.information.x + lyrics.information.width);
                    }
                    assert_eq!(view.get_layout_ratios().iter().collect::<Vec<_>>(), ratios);
                    view.invoke_toggle_artwork();
                    slint::platform::update_timers_and_animations();
                    assert_eq!(view.get_section(), section);
                    assert_eq!(view.get_songs_visible(), section == 0);
                    assert!(!view.get_lyrics_visible());
                    let collapsed = view.get_displayed_scene();
                    assert_eq!(collapsed.artwork, baseline.artwork);
                    assert_eq!(collapsed.queue, baseline.queue);
                    assert_eq!(collapsed.information, baseline.information);
                }
                view.invoke_navigate(2);
                slint::platform::update_timers_and_animations();
                assert!(!view.get_content_view() && !view.get_metadata_card_visible());
            }
        }
    }
    view.hide().unwrap();
}
#[test]
fn settings_library_integration_dynamic_sidebar_uses_current_unicode_measurement_and_stale_press_fences()
 {
    use slint::platform::{PointerEventButton, WindowEvent};
    let view = isolated_component();
    configure_window_palette(&view);
    view.set_ready(true);
    view.set_fields_available(true);
    view.set_song_font_size(40.);
    view.set_rail_choice(1);
    let label = "音".repeat(80);
    view.set_sidebar_labels(format!("Songs\nTitle\nPlaylists\nSettings\nExit\n{label}").into());
    view.set_group_fields(slint::ModelRc::new(slint::VecModel::from(vec![
        GroupFieldRow {
            token: "1".into(),
            label: "Title".into(),
            ..Default::default()
        },
        GroupFieldRow {
            token: "13".into(),
            label: label.into(),
            ..Default::default()
        },
    ])));
    view.set_group_scope("scope".into());
    view.set_group_display("display-a".into());
    view.window().set_size(slint::LogicalSize::new(624., 441.));
    view.show().unwrap();
    slint::platform::update_timers_and_animations();
    view.set_shown_scene(view.get_target_scene());
    let _ = view.window().take_snapshot().unwrap();
    let scene = view.get_displayed_scene();
    assert!(scene.rail <= 624. * 0.42 + 1. && scene.library.width > 0.);
    let seen = Rc::new(RefCell::new(Vec::new()));
    let record = seen.clone();
    view.on_group_field(move |field, scope, display| {
        record.borrow_mut().push((field, scope, display))
    });
    let position = slint::LogicalPosition::new(
        20.,
        view.get_sidebar_field_y() + view.get_sidebar_row_height() / 2.,
    );
    view.window().dispatch_event(WindowEvent::PointerPressed {
        position,
        button: PointerEventButton::Left,
    });
    view.set_group_display("display-b".into());
    slint::platform::update_timers_and_animations();
    view.window().dispatch_event(WindowEvent::PointerReleased {
        position,
        button: PointerEventButton::Left,
    });
    assert!(seen.borrow().is_empty());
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
        &*seen.borrow(),
        &[(
            SharedString::from("13"),
            SharedString::from("scope"),
            SharedString::from("display-b")
        )]
    );
    view.hide().unwrap();
}
