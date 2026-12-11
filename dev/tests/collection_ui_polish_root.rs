//! GPL-3.0-only. Actual composed tables, software-only geometry and callbacks.
use super::tests::isolated_component;
use super::*;
use std::cell::Cell;

fn settle(view: &MainWindow) {
    for _ in 0..3 {
        slint::platform::update_timers_and_animations();
        let _ = view.window().take_snapshot().unwrap();
    }
}

#[test]
fn root_songs_detail_share_stable_count_footer_and_scale_from_regular_text() {
    let view = isolated_component();
    configure_window_palette(&view);
    view.set_ready(true);
    view.set_detail_available(true);
    view.set_detail_token("synthetic-playlist".into());
    view.set_detail_name("Synthetic playlist".into());
    view.set_page_label("2 songs".into());
    view.set_selected_label("Synthetic song".into());
    let rows = slint::ModelRc::new(slint::VecModel::from(vec![
        slint::StandardListViewItem::from("Synthetic song"),
        slint::StandardListViewItem::from("Second song"),
    ]));
    view.set_rows(rows.clone());
    view.set_detail_model(rows);
    view.window().set_size(slint::LogicalSize::new(1150., 900.));
    view.show().unwrap();
    for section in [0, 4] {
        view.set_section(section);
        let mut previous = 0.;
        for font in [10., 14., 24., 40.] {
            view.set_song_font_size(font);
            view.set_table_has_checked(false);
            settle(&view);
            let (before, label, row) = if section == 0 {
                (
                    view.get_song_footer_rect(),
                    view.get_song_footer_label(),
                    view.get_song_row_height(),
                )
            } else {
                (
                    view.get_detail_footer_rect(),
                    view.get_detail_footer_label(),
                    view.get_detail_row_height(),
                )
            };
            assert!(label.starts_with("2 songs"));
            assert!(!label.contains("checked"));
            assert!(row > previous);
            previous = row;
            view.set_table_footer("1 checked".into());
            view.set_table_has_checked(true);
            settle(&view);
            let (after, label) = if section == 0 {
                (view.get_song_footer_rect(), view.get_song_footer_label())
            } else {
                (
                    view.get_detail_footer_rect(),
                    view.get_detail_footer_label(),
                )
            };
            assert_eq!(before, after);
            assert_eq!(label, "2 songs · 1 checked");
            assert!(after.y >= 0. && after.height >= 32.);
            println!("root section={section} font={font} row={row} footer={after:?}");
        }
    }
}

#[test]
fn root_footer_play_observation_and_tracked_callback_remain_intact() {
    use slint::platform::{PointerEventButton, WindowEvent};
    let view = isolated_component();
    view.set_ready(true);
    view.set_can_play(true);
    view.set_transport_blocked(false);
    view.window().set_size(slint::LogicalSize::new(1150., 900.));
    view.show().unwrap();
    settle(&view);
    let tracked = Rc::new(Cell::new(0));
    let seen = tracked.clone();
    view.on_play_pause(move || seen.set(seen.get() + 1));
    view.on_play(|| panic!("footer must retain the tracked play-pause route"));
    assert!(view.get_dock_play_enabled());
    let position =
        slint::LogicalPosition::new(view.get_dock_play_center_x(), view.get_dock_play_center_y());
    view.window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    view.window().dispatch_event(WindowEvent::PointerPressed {
        position,
        button: PointerEventButton::Left,
    });
    view.window().dispatch_event(WindowEvent::PointerReleased {
        position,
        button: PointerEventButton::Left,
    });
    assert_eq!(tracked.get(), 1);
    view.set_can_play(false);
    settle(&view);
    assert!(!view.get_dock_play_enabled());
}
