// GPL-3.0-only. Software renderer and synthetic input; no native picker/device.
use super::*;
use crate::ui::tests::key;

fn settle_library(view: &MainWindow) {
    for _ in 0..3 {
        slint::platform::update_timers_and_animations();
        let _ = view.window().take_snapshot().unwrap();
    }
}
fn export_library(view: &MainWindow, name: &str) {
    if let Some(directory) = std::env::var_os("KOUPHONIC_UI_LIBRARY_SNAPSHOT_DIR") {
        use std::io::Write;
        let directory = std::path::PathBuf::from(directory);
        assert!(
            directory.is_absolute()
                && directory.starts_with(std::env::current_dir().unwrap().join("dev/artifacts"))
        );
        let image = view.window().take_snapshot().unwrap();
        let mut file = std::io::BufWriter::new(
            std::fs::File::create_new(directory.join(format!("{name}.ppm"))).unwrap(),
        );
        write!(file, "P6\n{} {}\n255\n", image.width(), image.height()).unwrap();
        for pixel in image.as_slice() {
            file.write_all(&[pixel.r, pixel.g, pixel.b]).unwrap();
        }
        file.flush().unwrap();
    }
}
#[test]
fn ui_library_layout_picker_only_routing_and_confirmation_departure() {
    let view = isolated_component();
    configure_window_palette(&view);
    view.set_ready(true);
    view.set_section(2);
    view.show().unwrap();
    view.window().set_size(slint::LogicalSize::new(1000., 700.));
    let events = Rc::new(RefCell::new(Vec::new()));
    for (index, event) in [(0, "file"), (1, "folder"), (2, "cancel")] {
        let events = events.clone();
        let action = move || events.borrow_mut().push(event);
        match index {
            0 => view.on_pick_file(action),
            1 => view.on_pick_folder(action),
            _ => view.on_cancel_import(action),
        }
    }
    for index in [0, 1] {
        view.invoke_focus_settings_field(index);
        settle_library(&view);
        key(&view, slint::platform::Key::Return);
    }
    assert_eq!(&*events.borrow(), &["file", "folder"]);
    view.set_import_active(true);
    view.set_import_label("Generated import: 4 discovered, 2 committed, 1 error".into());
    view.invoke_focus_settings_field(2);
    settle_library(&view);
    key(&view, slint::platform::Key::Return);
    assert_eq!(&*events.borrow(), &["file", "folder", "cancel"]);
    view.invoke_choose_settings_category(1);
    settle_library(&view);
    assert!(view.get_import_active());
    view.invoke_choose_settings_category(0);
    settle_library(&view);
    assert!(view.get_import_label().contains("2 committed"));
    let cancelled = Rc::new(RefCell::new(Vec::new()));
    let capture = cancelled.clone();
    view.on_source_cancel(move |token| capture.borrow_mut().push(token));
    view.set_source_confirm_token("18446744073709551614".into());
    view.set_source_confirm_open(true);
    settle_library(&view);
    view.invoke_choose_settings_category(2);
    settle_library(&view);
    assert_eq!(
        cancelled.borrow().as_slice(),
        &[SharedString::from("18446744073709551614")]
    );
    assert_eq!(view.get_settings_focused_owner(), -1);
    key(&view, slint::platform::Key::Return);
    assert_eq!(
        cancelled.borrow().len(),
        1,
        "hidden confirmation cannot consume Return"
    );
    view.set_source_confirm_open(false); // Simulate the owner's cancellation publication.
    view.set_section(1); // Retired transient route cannot recreate an Add music workspace.
    settle_library(&view);
    assert_eq!(view.get_section(), 1);
    assert!(view.get_content_view());
    assert_eq!(&*events.borrow(), &["file", "folder", "cancel"]);
    view.hide().unwrap();
}
#[test]
fn ui_library_layout_source_controls_and_reference_pixels() {
    let view = isolated_component();
    configure_window_palette(&view);
    view.set_ready(true);
    view.set_section(2);
    view.set_source_window_first(0);
    view.set_source_total(3);
    view.set_source_catalog("1:3".into());
    view.set_source_rows_catalog(view.get_source_catalog());
    view.set_source_message("3 registered sources. Status is the last scan result.".into());
    let rows = (0..3_u64).map(|index| SourceRow {
        id: (9_007_199_254_740_993 + index).to_string().into(),
        request: "18446744073709551614".into(),
        path: format!("D:\\Generated\\Unicode-音楽-{index}").into(),
        name: format!("Unicode-音楽-{index}").into(),
        kind: "Folder".into(),
        details: "Ready (last scan) · 2 tracks".into(),
    }).collect::<Vec<_>>();
    view.set_source_rows(ModelRc::new(slint::VecModel::from(rows)));
    let add = Rc::new(Cell::new(0));
    let actions = add.clone();
    view.on_field_add(move || actions.set(actions.get() + 1));
    view.show().unwrap();
    view.window().set_size(slint::LogicalSize::new(1000., 700.));
    view.invoke_focus_settings_field(1);
    settle_library(&view);
    for expected in [0, 1, 2] {
        key(&view, slint::platform::Key::Tab);
        settle_library(&view);
        assert_eq!(view.get_settings_focused_field(), 3);
        assert_eq!(view.get_settings_source_focused_field(), expected);
    }
    key(&view, slint::platform::Key::Tab);
    settle_library(&view);
    key(&view, slint::platform::Key::Return);
    assert_eq!(add.get(), 1, "Tab from the last source reaches Add field");
    for (font, width, height, expanded) in [
        (14, 1000., 700., false),
        (14, 1000., 700., true),
        (14, 624., 441., false),
        (40, 624., 441., true),
    ] {
        view.set_song_font_size(font as f32);
        view.set_large_font_size(if font == 40 { 40 } else { 20 });
        view.set_rail_choice(i32::from(expanded));
        view.window()
            .set_size(slint::LogicalSize::new(width, height));
        view.invoke_focus_settings_category_index(0);
        view.invoke_scroll_section(0.);
        settle_library(&view);
        export_library(&view, &format!("library-{font}-{width}-{expanded}"));
        view.invoke_focus_settings_field(3);
        settle_library(&view);
        key(&view, slint::platform::Key::Tab);
        key(&view, slint::platform::Key::Tab);
        settle_library(&view);
        assert_eq!(view.get_settings_source_focused_field(), 2);
        export_library(&view, &format!("library-source-{font}-{width}-{expanded}"));
    }
    view.hide().unwrap();
}

mod source_entry_probe {
    slint::slint! {
        import { SourceEntry, SourceRow } from "../../src/source_panel.slint";
        import { CardRect, UiColors } from "../../src/workspace.slint";
        export component SourceEntryProbe inherits Window {
            in property <int> font-size: 14;
            in property <SourceRow> source-data;
            default-font-size: root.font-size * 1px;
            default-font-family: "Segoe UI";
            background: UiColors.window;
            entry := SourceEntry { x: 0px; y: 0px; width: root.width; source-data: root.source-data; available: true; }
            out property <bool> labels-contained: entry.labels-contained;
            out property <CardRect> action: entry.action-rect;
            out property <bool> stacked: entry.action-stacked;
            out property <length> text-bottom: entry.text-bottom;
            out property <length> entry-height: entry.height;
        }
    }
}
#[test]
fn ui_library_layout_source_entry_wraps_before_remove_label_clips() {
    drop(isolated_component());
    let view = source_entry_probe::SourceEntryProbe::new().unwrap();
    view.set_source_data(source_entry_probe::SourceRow {
        id: "1".into(),
        request: "1".into(),
        name: "Generated Unicode-音楽".into(),
        kind: "Folder".into(),
        path: "D:\\Generated\\Unicode-音楽\\long directory".into(),
        details: "Ready (last scan) · 2 tracks".into(),
    });
    view.show().unwrap();
    for font in [14, 40] {
        view.set_font_size(font);
        for width in [200., 320., 800.] {
            view.window()
                .set_size(slint::LogicalSize::new(width, 1000.));
            for _ in 0..3 {
                slint::platform::update_timers_and_animations();
                let _ = view.window().take_snapshot().unwrap();
            }
            let rect = view.get_action();
            assert!(view.get_labels_contained(), "font={font} width={width}");
            assert!(
                rect.x >= 0.
                    && rect.x + rect.width <= width + 0.5
                    && rect.width >= 32.
                    && rect.height >= 32.
            );
            assert!(rect.y + rect.height <= view.get_entry_height() + 0.5);
            if view.get_stacked() {
                assert!(rect.y >= view.get_text_bottom() + 7.5);
            }
            println!(
                "SOURCE_ENTRY font={font} width={width} stacked={} action={rect:?}",
                view.get_stacked()
            );
        }
    }
    view.hide().unwrap();
}
