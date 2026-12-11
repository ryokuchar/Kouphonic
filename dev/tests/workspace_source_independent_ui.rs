// GPL-3.0-only. Independent headless review; test-owned rendering only.
#[test]
fn independent_review_narrow_library_and_exact_thresholds() {
    use kouphonic::settings::{FontSettings, PresentationSettings};
    let view = isolated_component();
    register_preferences(&view);
    configure_window_palette(&view);
    view.set_ready(true);
    view.show().unwrap();
    let output = std::env::var_os("KOUPHONIC_INDEPENDENT_QA_DIR").map(std::path::PathBuf::from);
    if let Some(output) = &output {
        assert!(
            output.is_absolute()
                && output.starts_with(std::env::current_dir().unwrap().join("dev/artifacts"))
        );
    }
    view.set_import_active(true);
    for (label, fonts, expanded, width, height) in [
        ("default-minimum", FontSettings::default(), true, 624., 441.),
        (
            "maximum-default",
            FontSettings {
                large: 40,
                regular: 40,
                sidebar: 40,
                current_lyric: 64,
                other_lyrics: 64,
            },
            true,
            1000.,
            700.,
        ),
        (
            "maximum-minimum",
            FontSettings {
                large: 40,
                regular: 40,
                sidebar: 40,
                current_lyric: 64,
                other_lyrics: 64,
            },
            true,
            624.,
            441.,
        ),
    ] {
        view.window()
            .set_size(slint::LogicalSize::new(width, height));
        project_presentation(
            &view,
            PresentationSettings {
                fonts,
                sidebar_expanded: expanded,
                ..Default::default()
            },
        );
        view.set_section(2);
        view.set_settings_category(0);
        slint::platform::update_timers_and_animations();
        let image = view.window().take_snapshot().unwrap();
        if let Some(output) = &output {
            use std::io::Write;
            let mut file = std::io::BufWriter::new(
                std::fs::File::create_new(output.join(format!("{label}.ppm"))).unwrap(),
            );
            write!(file, "P6\n{} {}\n255\n", image.width(), image.height()).unwrap();
            for pixel in image.as_slice() {
                file.write_all(&[pixel.r, pixel.g, pixel.b]).unwrap();
            }
            file.flush().unwrap();
        }
    }
    view.window().set_size(slint::LogicalSize::new(1000., 700.));
    view.set_import_active(false);
    view.set_source_total(1);
    view.set_source_rows(ModelRc::new(slint::VecModel::from(vec![SourceRow {
        id: "1".into(),
        request: "1".into(),
        name: "Generated source".into(),
        kind: "Folder".into(),
        path: "D:\\Generated fixture\\music".into(),
        details: "Folder · Ready (last scan) · 1 track".into(),
    }])));
    view.set_source_message(
        "1 registered sources on this page. Status is the last scan result.".into(),
    );
    view.set_source_confirm_path("D:\\Generated fixture\\music".into());
    view.set_source_confirm_token("1".into());
    view.set_source_confirm_open(true);
    slint::platform::update_timers_and_animations();
    let _ = view.window().take_snapshot().unwrap();
    slint::platform::update_timers_and_animations();
    let image = view.window().take_snapshot().unwrap();
    if let Some(output) = &output {
        use std::io::Write;
        let mut file = std::io::BufWriter::new(
            std::fs::File::create_new(output.join("maximum-confirmation.ppm")).unwrap(),
        );
        write!(file, "P6\n{} {}\n255\n", image.width(), image.height()).unwrap();
        for pixel in image.as_slice() {
            file.write_all(&[pixel.r, pixel.g, pixel.b]).unwrap();
        }
        file.flush().unwrap();
    }
    view.set_source_confirm_open(false);
    // Production Slint metrics at exactly representable threshold equalities.
    project_presentation(&view, PresentationSettings::default());
    view.set_rail_choice(0);
    view.set_section(0);
    view.set_landscape_aspect(1.0);
    view.set_wide_aspect(2.0);
    view.set_landscape_width(640.);
    view.set_wide_width(1000.);
    slint::platform::update_timers_and_animations();
    let _ = view.window().take_snapshot().unwrap();
    for (panel_width, panel_height, expected) in [
        (639., 500., 0),
        (640., 640., 1),
        (1000., 500., 1),
        (1001., 500., 2),
    ] {
        // Workspace subtracts sidebar; dock height is already rendered/settled.
        view.window().set_size(slint::LogicalSize::new(
            panel_width + view.get_workspace_x(),
            panel_height + view.get_workspace_y() + view.get_dock_height(),
        ));
        slint::platform::update_timers_and_animations();
        assert_eq!(
            view.get_workspace_mode(),
            expected,
            "panel {panel_width}x{panel_height}"
        );
    }
    view.hide().unwrap();
}
