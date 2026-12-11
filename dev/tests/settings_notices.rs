// GPL-3.0-only. Real software-rendered controls and compiled notice binding.
#[path = "thumbnail_settings.rs"]
mod thumbnail_cache_controls;
use slint::{ComponentHandle, Model};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};
#[path = "popup_lifecycle.rs"]
mod popup_lifecycle;
#[path = "../../src/ui/recovery_focus.rs"]
mod recovery_focus;
#[path = "../../src/ui/details_width.rs"]
mod details_width;
#[path = "../../src/ui/oss_notices.rs"]
mod notices;
#[path = "../../src/ui/eq_popup_motion.rs"]
mod popup_motion;
#[allow(dead_code, reason = "The isolated settings notice fixture does not resize the startup client")]
#[path = "../../src/ui/preferences_ui.rs"]
mod preferences;
slint::slint! {
    export { Palette } from "std-widgets.slint";
    export { Typography } from "../../src/workspace.slint";
    export { MainWindow, OssRow, NotificationRow, PopupPolicy, SourceRow, FieldSettingsRow, DelimiterDraft, GroupValueRow, PlaylistDialogKind, DestinationPickerRow } from "../../src/main_window.slint";
    import { AdaptiveButton } from "../../src/adaptive_button.slint";
    import { SettingsActionPair } from "../../src/settings_controls.slint";
    import { PopupOpening } from "../../src/popup_motion.slint";
    import { PopupFooter, PopupFrame, PopupText, WindowPopup } from "../../src/popup_style.slint";
    import { AnimatedComboBox } from "../../src/animated_combo.slint";
    import { DelimiterSettings } from "../../src/delimiter_settings.slint";
    import { UiColors } from "../../src/workspace.slint";
    export component PopupWidthProbe inherits Window {
        in-out property <length> host-width: 600px;
        in-out property <bool> scored;
        in-out property <length> primary-width;
        in-out property <length> primary-word-width;
        in-out property <length> reading-width;
        in-out property <string> footer-label: "Close";
        in-out property <string> heading: "Short";
        in-out property <string> instructions;
        out property <length> surface-width: popup.surface-width;
        out property <length> instructions-height: prose.preferred-height;
        width: 1200px;
        height: 300px;
        default-font-family: "Segoe UI";
        default-font-size: 14px;
        popup := WindowPopup {
            width: root.host-width; height: parent.height;
            score-content-width: root.scored;
            preferred-surface-width: root.scored ? root.primary-width : content.preferred-width;
            primary-word-width: root.primary-word-width;
            reading-content-width: root.reading-width;
            content := VerticalLayout {
                width: popup.surface-width; height: self.preferred-height;
                PopupText { text: root.heading; measurement-limit: 350px; }
                prose := PopupText { text: root.instructions; measurement-limit: 0px; }
            }
            PopupFooter {
                host-width: popup.surface-width; host-height: popup.height;
                actions-height: close.height;
                close := AdaptiveButton { width: parent.width; label: root.footer-label; }
            }
        }
    }
    export component CompactWidthProbe inherits Window {
        width: 1600px; height: 400px;
        default-font-family: "Segoe UI"; default-font-size: 14px;
        in-out property <string> prose;
        out property <length> surface-width: popup.surface-width;
        out property <length> natural-text-width: body.intrinsic-width;
        out property <length> body-height: body.preferred-height;
        out property <length> full-width-height: wide.preferred-height;
        popup := PopupFrame {
            width: parent.width; height: parent.height;
            popup-open: true; compact: true; opening-speed: 3;
            compact-content-line-width: body.intrinsic-width;
            compact-lines: [body.sizing-line];
            content-height: body.preferred-height;
            body := PopupText { width: max(0px,popup.surface-width - 40px); text: root.prose; }
        }
        wide := PopupText { visible: false; width: 840px; text: root.prose; }
    }
    export component DelimiterLayoutProbe inherits Window {
        preferred-width:624px;preferred-height:700px;min-width:0px;min-height:0px;max-width:10000px;max-height:10000px;
        default-font-family:"Segoe UI";
        background:UiColors.window;
        in-out property <length> size:14px;default-font-size:root.size;
        callback activated(string);
        panel := DelimiterSettings {
            width:parent.width;height:self.preferred-height;available:true;revision:"revision-1";
            add(revision)=>{root.activated("add:" + revision);}
        }
    }
    export component SizingProbe inherits Window {
        preferred-width:624px;preferred-height:900px;min-width:0px;min-height:0px;max-width:10000px;max-height:10000px;default-font-family:"Segoe UI";
        in-out property <length> size:14px; default-font-size: root.size;
        in-out property <string> label:"Save";
        in-out property <bool> icon-only;
        out property <length> natural: first.natural-width;
        out property <length> first-width: first.width;
        out property <length> second-width: second.width;
        out property <bool> stacked: pair.stacked;
        out property <bool> contained: first.label-contained && second.label-contained;
        pair := SettingsActionPair {
            width:parent.width; first-natural:first.natural-width; second-natural:second.natural-width;
            first-height:first.height;second-height:second.height;
            first := AdaptiveButton { width:pair.cell-width;label:root.label;icon-only:root.icon-only;glyph:root.icon-only ? "\u{e74d}" : ""; }
            second := AdaptiveButton {x:pair.second-x;y:pair.second-y;width:pair.cell-width;label:"Cancel";}
        }
    }
    export component MotionProbe inherits Window {
        width:360px;height:400px;
        in-out property <bool> shown;
        in-out property <bool> allowed:true;
        in-out property <int> speed;
        out property <float> progress:opening.progress;
        out property <bool> active:opening.active;
        opening := PopupOpening {shown:root.shown;allowed:root.allowed;speed:root.speed;}
        combo := AnimatedComboBox {x:12px;y:12px;width:300px;model:["First","Second 音楽","Third"];accessible-label:"Choices";selected(value)=>{root.chosen(value);}}
        public function open-choices(){combo.show-choices();}
        public function close-choices(){combo.close-choices();}
        public function focus-choice(){combo.focus();}
        out property <int> selected:combo.current-index;
        out property <string> value:combo.current-value;
        callback chosen(string);
    }
}

#[test]
fn popup_width_resolves_content_and_window_bounds_without_measuring_the_footer() {
    platform();
    let probe = PopupWidthProbe::new().unwrap();
    probe.set_instructions("Short instructions.".into());
    render(&probe);
    let short_height = probe.get_instructions_height();
    assert_eq!(probe.get_surface_width(), 240.);

    probe.set_instructions("One long instruction wraps within the chosen width. ".repeat(20).into());
    render(&probe);
    assert_eq!(probe.get_surface_width(), 240.);
    assert!(probe.get_instructions_height() > short_height);

    probe.set_heading("Extended content 雪 ".repeat(20).into());
    assert_eq!(probe.get_surface_width(), 350.);
    probe.set_heading("Short".into());
    probe.set_host_width(1000.);
    assert_eq!(probe.get_surface_width(), 300.);
    probe.set_host_width(3000.);
    assert_eq!(probe.get_surface_width(), 640.);
    probe.set_host_width(200.);
    assert_eq!(probe.get_surface_width(), 128.);
}

#[test]
fn scored_popup_width_favors_primary_content_over_a_long_outlier() {
    platform();
    let probe = PopupWidthProbe::new().unwrap();
    probe.set_scored(true);
    probe.set_host_width(1600.);
    probe.set_primary_width(190.);
    assert_eq!(probe.get_surface_width(), 240.);

    probe.set_reading_width(230.);
    assert_eq!(probe.get_surface_width(), 270.);
    probe.set_primary_width(320.);
    probe.set_reading_width(1400.);
    assert_eq!(probe.get_surface_width(), 320.);
    probe.set_footer_label("A much longer footer label ".repeat(20).into());
    render(&probe);
    assert_eq!(probe.get_surface_width(), 320.);

    probe.set_host_width(280.);
    assert_eq!(probe.get_surface_width(), 208.);
}

#[test]
fn scored_popup_width_can_choose_intermediate_wrap_widths() {
    platform();
    let probe = PopupWidthProbe::new().unwrap();
    probe.set_scored(true);
    probe.set_host_width(800.);
    probe.set_primary_width(190.);
    probe.set_reading_width(649.);
    assert_eq!(probe.get_surface_width(), 257., "a small increase can save the fourth line");

    probe.set_reading_width(0.);
    probe.set_primary_width(680.);
    assert_eq!(probe.get_surface_width(), 360., "primary content cannot fit on one line even at the cap");
}

#[test]
fn scored_popup_width_bounds_prose_and_fits_a_word_with_fractional_metrics() {
    platform();
    let probe = PopupWidthProbe::new().unwrap();
    probe.set_scored(true);
    probe.set_host_width(800.);
    probe.set_primary_width(190.);
    for reading in [696., 714., 715., 4000.] {
        probe.set_reading_width(reading);
        assert_eq!(probe.get_surface_width(), 272., "prose width {reading}");
    }

    probe.set_reading_width(0.);
    probe.set_primary_word_width(221.5);
    assert_eq!(probe.get_surface_width(), 262.);
    probe.set_host_width(329.5);
    assert_eq!(probe.get_surface_width(), 257.5, "a fractional host bound wins over rounding");
}

#[test]
fn scored_popup_width_can_reduce_an_unavoidable_word_break_near_the_viewport_limit() {
    platform();
    let probe = PopupWidthProbe::new().unwrap();
    probe.set_scored(true);
    probe.set_host_width(332.);
    probe.set_primary_word_width(600.);
    assert_eq!(probe.get_surface_width(), 260.);
    probe.set_primary_word_width(170.);
    assert_eq!(probe.get_surface_width(), 240.);
}

#[test]
fn compact_popup_saves_width_when_shaping_keeps_the_same_number_of_lines() {
    platform();
    let view = CompactWidthProbe::new().unwrap();
    view.set_prose("calm ".repeat(36).trim_end().into());
    render(&view);
    assert!(view.get_natural_text_width() > 840.);
    assert!(view.get_surface_width() < 880., "a narrower budget fits the same two lines");
    assert_eq!(view.get_body_height(), view.get_full_width_height());
    view.set_prose("Short title".into());
    assert_eq!(view.get_surface_width(), 200.);
    assert_eq!(view.get_body_height(), view.get_full_width_height());
}

#[test]
fn typography_settings_project_before_the_event_loop_and_keep_saved_values() {
    notice_window(|view| {
        for (large, current, other) in [(40, 64, 63), (10, 13, 12), (20, 29, 20)] {
            let mut saved = preferences::read_presentation(view);
            saved.fonts.large = large;
            saved.fonts.current_lyric = current;
            saved.fonts.other_lyrics = other;
            saved.validate().unwrap();
            preferences::project_presentation(view, saved);
            // Shared consumers must see the same saved sizes immediately,
            // without servicing timers or rendering another frame first.
            let typography = view.global::<Typography>();
            assert_eq!(typography.get_large(), large as f32, "title projection");
            assert_eq!(typography.get_current_lyric(), current as f32, "current lyric projection");
            assert_eq!(typography.get_other_lyrics(), other as f32, "other lyric projection");
            assert_eq!(preferences::read_presentation(view), saved);
        }
    });
}

#[test]
fn typography_settings_reflow_open_license_without_retarget_or_focus_loss() {
    notice_window(|view| {
        view.invoke_focus_settings_field(0);
        render(view);
        view.invoke_oss_requested(0);
        render(view);
        let title = view.get_license_title();
        let text = view.get_license_text();
        let initial_height = view.get_license_text_viewport_height();
        view.set_large_font_size(40);
        assert_eq!(view.global::<Typography>().get_large(), 40.);
        // Read the actual open popup's geometry before any event-loop tick.
        assert!(view.get_license_text_viewport_height() < initial_height);
        render(view);
        assert!(view.get_license_open());
        assert_eq!(view.get_license_title(), title);
        assert_eq!(view.get_license_text(), text);
        key(view, slint::platform::Key::Tab);
        key(view, slint::platform::Key::PageDown);
        render(view);
        assert!(view.get_license_text_scroll_y() < 0.);
        key(view, slint::platform::Key::Escape);
        render(view);
        assert!(!view.get_license_open());
        assert_eq!(view.get_settings_focused_field(), 0);
        view.set_large_font_size(20);
        assert_eq!(view.global::<Typography>().get_large(), 20.);
        view.invoke_oss_requested(0);
        render(view);
        assert_eq!(view.get_license_title(), title);
        assert_eq!(view.get_license_text(), text);
        key(view, slint::platform::Key::Escape);
        render(view);
        assert_eq!(view.get_settings_focused_field(), 0);
    });
}
fn platform() -> Rc<Cell<Duration>> {
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
    struct TestPlatform(Rc<Cell<Duration>>);
    impl slint::platform::Platform for TestPlatform {
        fn create_window_adapter(
            &self,
        ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
            Ok(MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer))
        }
        fn duration_since_start(&self) -> Duration {
            self.0.get()
        }
    }
    let time = Rc::new(Cell::new(Duration::ZERO));
    slint::platform::set_platform(Box::new(TestPlatform(time.clone()))).unwrap();
    time
}
fn render(view: &impl ComponentHandle) {
    if view.window().size().width == 0 {
        view.window().set_size(slint::LogicalSize::new(624., 700.));
    }
    view.show().unwrap();
    for _ in 0..3 {
        slint::platform::update_timers_and_animations();
        view.window().take_snapshot().unwrap();
    }
}
fn key(view: &impl ComponentHandle, key: slint::platform::Key) {
    let text: slint::SharedString = key.into();
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed { text: text.clone() });
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyReleased { text });
}
fn snapshot(view: &impl ComponentHandle, name: &str) {
    if let Some(root) = std::env::var_os("KOUPHONIC_SETTINGS_RENDER_ROOT") {
        let shot = view.window().take_snapshot().unwrap();
        image::save_buffer(
            std::path::PathBuf::from(root).join(name),
            shot.as_bytes(),
            shot.width(),
            shot.height(),
            image::ColorType::Rgba8,
        )
        .unwrap();
    }
}

fn notice_window(test: impl FnOnce(&MainWindow) + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(4 * 1024 * 1024)
        .spawn(move || {
            platform();
            let view = MainWindow::new().unwrap();
            notices::attach(&view);
            view.set_github_configured(true);
            recovery_focus::attach(&view);
            let _motion = popup_motion::PopupMotion::attach(&view);
            view.set_ready(true);
            view.set_motion_speed_index(3);
            view.set_section(2);
            view.invoke_choose_settings_category(5);
            view.window().set_size(slint::LogicalSize::new(1280., 800.));
            render(&view);
            test(&view);
            view.hide().unwrap();
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn settings_notification_surface_stays_visible_above_the_equalizer() {
    notice_window(|view| {
        use slint::{ModelRc, VecModel};
        view.set_notification_rows(ModelRc::new(VecModel::from(vec![NotificationRow {
            id: "settings".into(),
            text: "EQ saved. Live update unavailable.".into(),
            error: true,
            ..Default::default()
        }])));
        render(view);
        let before = view.window().take_snapshot().unwrap();
        let stack_height = view.get_notification_stack_height() as usize;
        assert!(stack_height > 0);
        view.set_eq_visible(true);
        render(view);
        let after = view.window().take_snapshot().unwrap();
        // Include both notification controls and text in the comparison.
        let stride = before.width() as usize * 4;
        for row in 3..stack_height.saturating_sub(3) {
            let start = row * stride;
            assert_eq!(&before.as_bytes()[start..start + stride],
                       &after.as_bytes()[start..start + stride]);
        }
        let middle = before.height() as usize / 2 * stride;
        assert_ne!(&before.as_bytes()[middle..middle + stride],
                   &after.as_bytes()[middle..middle + stride]);
    });
}

#[test]
fn playback_settings_notification_actions_are_keyboard_reachable() {
    use slint::private_unstable_api::re_exports::WindowInner;
    use slint::{ModelRc, VecModel};
    notice_window(|view| {
        view.invoke_choose_settings_category(1);
        view.window().set_size(slint::LogicalSize::new(624., 700.));
        view.set_song_font_size(38.);
        view.set_notification_rows(ModelRc::new(VecModel::from(vec![NotificationRow {
            id: "audio".into(),
            text: "Saved audio revision 2. Apply now to restart this track from the current position.".into(),
            action: "Apply now".into(),
            action_token: "apply-audio:2:3:4:5".into(),
            settings: true,
            fixed_height: false,
            ..Default::default()
        }])));
        let action = Rc::new(RefCell::new(None));
        let sink = action.clone();
        view.on_notification_action(move |id, token| *sink.borrow_mut() = Some((id, token)));
        let dismiss = Rc::new(RefCell::new(None));
        let sink = dismiss.clone();
        view.on_notification_dismiss(move |id| *sink.borrow_mut() = Some(id));
        render(view);
        view.invoke_focus_settings_field(1);
        render(view);
        assert_eq!(view.get_settings_focused_field(), 1);
        let origin = WindowInner::from_pub(view.window()).focus_item.borrow().upgrade().unwrap();
        assert!(origin.is_visible(), "Playback control must be visible before sending F6");

        key(view, slint::platform::Key::F6);
        assert_eq!(view.get_focused_notification_id(), "audio");
        key(view, slint::platform::Key::Tab);
        assert_eq!(view.get_focused_notification_id(), "audio");
        key(view, slint::platform::Key::Return);
        assert_eq!(*action.borrow(), Some(("audio".into(), "apply-audio:2:3:4:5".into())));
        key(view, slint::platform::Key::Tab);
        key(view, slint::platform::Key::Return);
        assert_eq!(*dismiss.borrow(), Some("audio".into()));
        key(view, slint::platform::Key::F6);
        assert_eq!(view.get_settings_focused_field(), 1);
    });
}

#[test]
fn settings_notification_wraps_and_remains_operable_in_profile_dialog() {
    use slint::private_unstable_api::re_exports::WindowInner;
    use slint::{ModelRc, VecModel};
    notice_window(|view| {
        view.set_song_font_size(38.);
        view.window().set_size(slint::LogicalSize::new(624., 441.));
        view.set_notification_rows(ModelRc::new(VecModel::from(vec![NotificationRow {
            id: "settings".into(),
            text: "EQ saved.".into(),
            error: true,
            settings: true,
            fixed_height: false,
            ..Default::default()
        }])));
        render(view);
        let called = Rc::new(std::cell::Cell::new(0));
        let sink = called.clone();
        view.on_notification_dismiss(move |_| sink.set(sink.get() + 1));
        let action = Rc::new(RefCell::new(None));
        let sink = action.clone();
        view.on_notification_action(move |id, token| { *sink.borrow_mut() = Some((id, token)); });
        view.set_eq_visible(true);
        view.set_eq_dialog(3);
        render(view);
        let focus = || WindowInner::from_pub(view.window()).focus_item.borrow().upgrade().unwrap();
        let original = focus();
        let short = view.get_notification_stack_height();
        let short_top = view.get_eq_profile_dialog_y();
        let text = "EQ saved. Live update unavailable. ".repeat(12);
        view.set_notification_rows(ModelRc::new(VecModel::from(vec![NotificationRow {
            id: "later".into(),
            text: text.into(),
            action: "Apply pending settings".into(),
            action_token: "reload".into(),
            error: true,
            settings: true,
            fixed_height: false,
            ..Default::default()
        }])));
        render(view);
        assert!(view.get_notification_stack_height() > short);
        assert!(view.get_notification_stack_height() <= 111.);
        assert_eq!(focus(), original);
        assert!(view.get_notification_interactive());
        assert!((view.get_eq_profile_dialog_y() - short_top - (view.get_notification_stack_height() - short)).abs() < 0.5);
        assert!((view.get_eq_profile_dialog_y() - view.get_notification_stack_height() - 8.).abs() < 0.5);
        assert!((view.get_eq_profile_dialog_y() + view.get_eq_profile_dialog_height() - 433.).abs() < 0.5);
        let (_, y, _, h) = rect(&accessible_matching(view, "Close", true));
        assert!((y + h - 425.).abs() < 0.5);

        key(view, slint::platform::Key::F6);
        key(view, slint::platform::Key::Tab);
        key(view, slint::platform::Key::Return);
        assert_eq!(*action.borrow(), Some(("later".into(), "reload".into())));
        key(view, slint::platform::Key::F6);
        assert_eq!(focus(), original);

        let (x, y, w, h) = rect(&accessible(view, "Dismiss notification"));
        click(view, x + w / 2., y + h / 2.);
        assert_eq!(called.get(), 1);
        assert_eq!(view.get_eq_dialog(), 3);

        let weak = view.as_weak();
        view.on_eq_action(move |action, _| {
            assert_eq!(action, 13);
            weak.unwrap().set_eq_dialog(0);
        });
        if view.get_focused_notification_id().is_empty() { key(view, slint::platform::Key::F6); }
        assert!(!view.get_focused_notification_id().is_empty());
        key(view, slint::platform::Key::Escape);
        render(view);
        assert_eq!(view.get_eq_dialog(), 0);
        assert!(view.get_eq_visible(), "Escape dismisses the front profile dialog only");
    });
}

#[test]
fn eq_notice_uses_its_current_height_and_preview_changes_keep_editor_geometry_stable() {
    use slint::{ModelRc, VecModel};
    notice_window(|view| {
        view.set_eq_visible(true);
        let geometry = || {
            (view.get_eq_panel_y(), view.get_eq_panel_height(), view.get_eq_content_height())
        };
        for (width, font_size, expected_width) in [
            (624., 14., 552.),
            (624., 26., 552.),
            (510., 40., 438.),
            (1280., 14., 960.),
            (1600., 40., 1120.),
        ] {
            view.window().set_size(slint::LogicalSize::new(width, 700.));
            view.set_song_font_size(font_size);
            let mut row = NotificationRow {
                id: "eq".into(),
                text: "EQ settings applied to playback.".into(),
                settings: true,
                ..Default::default()
            };
            let publish = |row| view.set_notification_rows(ModelRc::new(VecModel::from(vec![row])));
            view.set_eq_graph_draft(false);
            view.set_eq_draft(false);
            view.set_eq_enabled(true);
            view.set_eq_graph_status("Preview: 48000 Hz, f32 · Saved EQ preview composite (blue) · Current candidate not supplied; retained coefficient preview · Selected band (amber) · No confirmed applied response · Approximate curve · EQ-only response; gain excluded.".into());
            publish(row.clone());
            render(view);
            let actual_width = view.get_eq_panel_width();
            assert!((actual_width - expected_width).abs() < 0.5, "EQ width {actual_width} at {width}px with {font_size}px text");
            if width >= 1280. {
                assert!(view.get_eq_plot_width() >= 800.);
            }
            let applied = geometry();
            row.text = "EQ settings saved. Applying to playback…".into();
            publish(row.clone());
            render(view);
            let applying = geometry();
            let dismiss_rect = rect(&accessible(view, "Dismiss notification"));
            if font_size == 14. {
                assert_eq!(applying, applied);
            }
            view.set_eq_graph_draft(true);
            view.set_eq_draft(true);
            view.set_eq_graph_status("Draft preview.".into());
            render(view);
            assert_eq!(geometry(), applying);
            assert_eq!(rect(&accessible(view, "Dismiss notification")), dismiss_rect);

            row.text = "EQ saved. Live update exceeds the resource limit. Apply now to restart this track from the current position.".into();
            row.action = "Apply now".into();
            row.action_token = "apply-eq:1:4:5:6".into();
            row.error = true;
            row.fixed_height = true;
            publish(row);
            render(view);
            let warning = geometry();
            let dismiss_rect = rect(&accessible(view, "Dismiss notification"));
            if font_size == 14. {
                assert!(warning.0 > applied.0);
            }
            view.set_eq_graph_draft(false);
            view.set_eq_draft(false);
            view.set_eq_enabled(false);
            view.set_eq_graph_status("Preview qualification detail. ".repeat(30).into());
            render(view);
            assert_eq!(geometry(), warning);
            assert_eq!(rect(&accessible(view, "Dismiss notification")), dismiss_rect);

            let action = Rc::new(RefCell::new(None));
            let sink = action.clone();
            view.on_notification_action(move |id, token| *sink.borrow_mut() = Some((id, token)));
            key(view, slint::platform::Key::F6);
            key(view, slint::platform::Key::Tab);
            key(view, slint::platform::Key::Return);
            assert_eq!(*action.borrow(), Some(("eq".into(), "apply-eq:1:4:5:6".into())));
            key(view, slint::platform::Key::F6);
        }
    });
}

#[test]
fn playback_output_status_does_not_move_audio_preferences_controls() {
    notice_window(|view| {
        view.invoke_choose_settings_category(1);
        for width in [624., 1280.] {
            view.window().set_size(slint::LogicalSize::new(width, 700.));
            view.set_audio_exclusive(false);
            view.set_audio_fixed(true);
            view.set_audio_status("Saved preferences revision 2: Shared. Output released.".into());
            render(view);
            let shared = view.get_settings_rate_y();
            view.set_audio_exclusive(true);
            view.set_audio_status("Saved preferences revision 3: Exclusive. Output active. ".repeat(16).into());
            view.set_output_label("Actual output: Shared, 48000 Hz. ".repeat(12).into());
            render(view);
            assert_eq!(view.get_settings_rate_y(), shared);
        }
    });
}

#[test]
fn destination_picker_uses_live_window_bounds_and_keeps_close_fixed() {
    notice_window(|view| {
        view.window().set_size(slint::LogicalSize::new(624., 441.));
        let notice = || NotificationRow {
            id: "picker-notice".into(),
            text: "Synthetic notice".into(),
            ..Default::default()
        };
        view.set_notification_rows(slint::ModelRc::new(slint::VecModel::from(vec![notice()])));
        let weak = view.as_weak();
        view.on_notification_dismiss(move |_| {
            let view = weak.unwrap();
            view.invoke_prepare_notification_publication(false, false);
            view.set_notification_rows(Default::default());
        });
        view.set_picker_session("picker-test".into());
        view.set_destination_picker_open(true);
        render(view);
        let surface = view.get_picker_surface_rect();
        assert!((surface.x - 36.).abs() < 0.5);
        assert!((surface.x + surface.width - 588.).abs() < 0.5);
        assert!((surface.y - view.get_notification_stack_height() - 8.).abs() < 0.5);
        assert!((surface.y + surface.height - 433.).abs() < 0.5);
        let close = accessible_matching(view, "Close", true);
        let close_rect = rect(&close);
        assert!((close_rect.1 + close_rect.3 - 425.).abs() < 0.5);
        wheel(view, 140., surface.y + 90., -300.);
        assert_eq!(rect(&close), close_rect);

        let (x, y, w, h) = rect(&accessible(view, "Dismiss notification"));
        click(view, x + w / 2., y + h / 2.);
        render(view);
        assert!(view.get_destination_picker_open());
        assert!((view.get_picker_surface_rect().y - 8.).abs() < 0.5);
        assert_eq!(rect(&close), close_rect);
        click(view, 18., 210.);
        assert!(!view.get_destination_picker_open());

        view.set_destination_picker_open(true);
        render(view);
        click(view, 606., 210.);
        assert!(!view.get_destination_picker_open());

        view.set_destination_picker_open(true);
        render(view);
        let (x, y, w, h) = rect(&accessible_matching(view, "Close", true));
        click(view, x + w / 2., y + h / 2.);
        assert!(!view.get_destination_picker_open());

        view.window().set_size(slint::LogicalSize::new(1280., 700.));
        view.set_destination_picker_open(true);
        render(view);
        let compact = view.get_picker_surface_rect();
        assert!(compact.width >= 636. && compact.width < 850., "{compact:?}");
        assert!((compact.x * 2. + compact.width - 1280.).abs() < 0.5);
        let name = |length| DestinationPickerRow {
            token: "playlist-1".into(), label: format!("{} 音楽", "W".repeat(length)).into(),
            ready: true, enabled: true, reason: Default::default(),
        };
        let rows = Rc::new(slint::VecModel::from(vec![name(19)]));
        view.set_picker_playlists(slint::ModelRc::from(rows.clone()));
        render(view);
        let medium = view.get_picker_surface_rect().width;
        rows.set_row_data(0, name(80));
        render(view);
        let long = view.get_picker_surface_rect();
        assert!(medium > compact.width && long.width >= medium && long.width <= compact.width + 96.,
            "bounded destination-name contribution: {} -> {medium} -> {}", compact.width, long.width);
        click(view, long.x - 8., long.y + 40.);
        assert!(!view.get_destination_picker_open());
    });
}

#[test]
fn destination_add_keeps_its_full_pointer_target_beside_the_scrollbar() {
    use slint::{ModelRc, VecModel};

    notice_window(|view| {
        view.set_picker_session("picker-test".into());
        view.set_picker_source_ready(true);
        view.set_picker_playlist_revision("playlist-revision".into());
        view.set_picker_playlists(ModelRc::new(VecModel::from(
            (0..60).map(|index| DestinationPickerRow {
                token: format!("id-{index}").into(),
                label: format!("Destination {index}").into(),
                ready: true,
                enabled: true,
                reason: "".into(),
            }).collect::<Vec<_>>(),
        )));
        view.on_picker_issue_request(|_| "request".into());
        let appended = Rc::new(RefCell::new(Vec::new()));
        let sink = appended.clone();
        view.on_picker_append(move |_, _, token, _, _| sink.borrow_mut().push(token));
        view.set_destination_picker_open(true);
        render(view);
        let (x, y, width, height) = rect(&accessible(view, "Add to Destination 0"));
        click(view, x + width - 2., y + height / 2.);
        assert_eq!(appended.borrow().as_slice(), &["id-0"]);
    });
}

#[test]
fn settings_interactions_workspace_projection_retains_model_and_untouched_cuts() {
    notice_window(|view| {
        use slint::private_unstable_api::re_exports::{AccessibilityAction, AccessibleStringProperty};
        preferences::project_presentation(view, Default::default());
        preferences::register_preferences(view);
        let model = view.get_layout_ratios();
        let original = preferences::read_presentation(view).workspace;
        view.invoke_threshold_edited(1, "1100".into());
        assert_eq!(view.get_layout_ratios(), model, "threshold edits retain the ratio model");
        assert_eq!(preferences::read_presentation(view).workspace.ratios, original.ratios);
        view.invoke_threshold_edited(1, "invalid".into());
        view.invoke_choose_settings_category(3);
        render(view);
        view.invoke_focus_settings_field(2);
        render(view);
        assert_eq!(view.get_settings_focused_field(), 2);
        let width = accessible(view, "Stacked → Split: Minimum width");
        width.accessible_action(&AccessibilityAction::SetValue("invalid".into()));
        key(view, slint::platform::Key::Return);
        render(view);
        assert_eq!(width.accessible_string_property(AccessibleStringProperty::Value).as_deref(), Some("1100"));
        assert!(!view.get_preference_warning().is_empty());
        assert_eq!(view.get_layout_ratios(), model);
        for index in 0..13 {
            let before = preferences::read_presentation(view).workspace;
            view.invoke_ratio_edited(index, (before.ratios[index as usize] + 0.01) as f32);
            assert_eq!(view.get_layout_ratios(), model, "divider edits retain the ratio model");
            let after = preferences::read_presentation(view).workspace;
            assert_ne!(after.ratios[index as usize], before.ratios[index as usize]);
            for other in 0..13 {
                if other != index as usize { assert_eq!(after.ratios[other], before.ratios[other]); }
            }
        }
        let saved = preferences::read_presentation(view);
        saved.validate().unwrap();
        let bytes = serde_json::to_vec(&saved).unwrap();
        let restored = serde_json::from_slice(&bytes).unwrap();
        preferences::project_presentation(view, restored);
        assert_eq!(preferences::read_presentation(view), saved);
        assert_eq!(view.get_layout_ratios(), model);
    });
}

#[test]
fn settings_interactions_expanded_stacked_dividers_resize_each_column_independently() {
    use slint::platform::{Key, PointerEventButton, WindowEvent};

    notice_window(|view| {
        view.set_section(0);
        preferences::register_preferences(view);
        view.set_rail_choice(0);
        let mut settings = preferences::read_presentation(view).workspace;
        settings.ratios[9] = 0.63;
        preferences::project_workspace(view, settings);
        view.window()
            .set_size(slint::LogicalSize::new(1000.0, 700.0));
        render(view);
        let collapsed = view.get_target_scene();
        view.invoke_toggle_artwork();
        render(view);
        assert!(view.get_lyrics_visible());
        assert_eq!(view.get_workspace_mode(), 0);

        let drag = |index, dx, dy| {
            let seam = view.get_active_dividers().row_data(index).unwrap().rect;
            let start = slint::LogicalPosition::new(
                view.get_workspace_x() + seam.x + seam.width / 2.0,
                view.get_workspace_y() + seam.y + seam.height / 2.0,
            );
            let end = slint::LogicalPosition::new(start.x + dx, start.y + dy);
            view.window().dispatch_event(WindowEvent::PointerPressed {
                position: start,
                button: PointerEventButton::Left,
            });
            view.window().dispatch_event(WindowEvent::PointerMoved { position: end });
            assert!(view.get_divider_dragging());
            view.window().dispatch_event(WindowEvent::PointerReleased {
                position: end,
                button: PointerEventButton::Left,
            });
            assert!(!view.get_divider_dragging());
            render(view);
            let scene = view.get_target_scene();
            assert_eq!(view.get_displayed_scene(), scene);
            scene
        };

        let initial = view.get_target_scene();
        assert_eq!(initial.artwork.height, initial.queue.height);
        let left = drag(1, 0.0, 48.0);
        assert!((left.artwork.height - initial.artwork.height - 48.0).abs() < 0.1);
        assert_eq!(left.queue, initial.queue);
        assert_eq!(left.information, initial.information);
        assert_eq!(
            preferences::read_presentation(view).workspace.expanded_right_ratio,
            Some(0.63)
        );

        let right = drag(2, 0.0, -60.0);
        assert!((right.queue.height - left.queue.height + 60.0).abs() < 0.1);
        assert_eq!(right.artwork, left.artwork);
        assert_eq!(right.lyrics, left.lyrics);
        key(view, Key::DownArrow);
        let keyboard = view.get_target_scene();
        assert!((keyboard.queue.height - right.queue.height - 10.0).abs() < 0.1);
        assert_eq!(keyboard.artwork, right.artwork);
        assert_eq!(keyboard.lyrics, right.lyrics);

        view.invoke_toggle_artwork();
        assert_eq!(view.get_target_scene(), collapsed);
        view.invoke_toggle_artwork();
        render(view);
        assert_eq!(view.get_target_scene(), keyboard);

        let columns = drag(0, 40.0, 0.0);
        assert!((columns.artwork.width - keyboard.artwork.width - 40.0).abs() < 0.1);
        assert_eq!(columns.artwork.x, columns.lyrics.x);
        assert_eq!(columns.artwork.width, columns.lyrics.width);
        assert_eq!(columns.queue.x, columns.information.x);
        assert_eq!(columns.queue.width, columns.information.width);
        assert_eq!(columns.artwork.height, keyboard.artwork.height);
        assert_eq!(columns.queue.height, keyboard.queue.height);
    });
}

#[test]
fn settings_interactions_appearance_keyboard_reaches_each_control_and_reveals_it() {
    notice_window(|view| {
        view.invoke_choose_settings_category(2);
        for font in [14., 40.] {
            view.set_song_font_size(font);
            view.window().set_size(slint::LogicalSize::new(624., 441.));
            render(view);
            view.invoke_focus_settings_category_index(5);
            render(view);
            key(view, slint::platform::Key::Tab);
            render(view);
            assert_eq!(view.get_settings_focused_field(), 7, "Color theme at {font}");
            let order = [0, 1, 2, 3, 4, 5, 6];
            let labels = ["Large text (titles)", "Regular text and icons", "Current lyric", "Other lyrics",
                "Active lyric opacity (%)", "Other lyric opacity (%)", "Resume lyric follow after (seconds)"];
            for (&index, label) in order.iter().zip(labels) {
                key(view, slint::platform::Key::Tab);
                render(view);
                assert_eq!(view.get_settings_focused_field(), index, "{label} at {font}");
                let (_, y, _, h) = rect(&accessible(view, label));
                let top = view.get_settings_visible_top();
                assert!(y >= top - 1. && y + h.min(view.get_settings_visible_height()) <= top + view.get_settings_visible_height() + 1., "{label} revealed at {font}: y={y} h={h}");
            }
            for index in order[..order.len()-1].iter().rev().copied().chain([7]) {
                view.window().dispatch_event(slint::platform::WindowEvent::KeyPressed { text: slint::platform::Key::Shift.into() });
                key(view, slint::platform::Key::Tab);
                view.window().dispatch_event(slint::platform::WindowEvent::KeyReleased { text: slint::platform::Key::Shift.into() });
                render(view);
                assert_eq!(view.get_settings_focused_field(), index, "reverse Tab at {font}");
            }
        }
    });
}

#[test]
fn settings_interactions_cached_workspace_edits_cannot_change_modal_or_closing_preferences() {
    notice_window(|view| {
        preferences::project_presentation(view, Default::default());
        preferences::register_preferences(view);
        let before = preferences::read_presentation(view);
        view.invoke_oss_requested(0);
        assert!(view.get_license_open());
        view.invoke_threshold_edited(1, "1100".into());
        view.invoke_ratio_edited(0, 0.42);
        assert_eq!(preferences::read_presentation(view), before);
        view.invoke_dismiss_license();
        view.set_closing(true);
        view.invoke_threshold_edited(1, "1100".into());
        view.invoke_ratio_edited(0, 0.42);
        assert_eq!(preferences::read_presentation(view), before);
        view.set_closing(false);
        view.invoke_threshold_edited(1, "1100".into());
        assert_eq!(preferences::read_presentation(view).workspace.landscape_width, 1100);
    });
}

#[test]
fn shared_text_size_restores_sidebar_value_and_resizes_text_and_sidebar_on_edit() {
    use slint::private_unstable_api::re_exports::{
        AccessibilityAction as Action, AccessibleStringProperty as Property,
    };
    notice_window(|view| {
        let mut original = kouphonic::settings::PresentationSettings::default();
        original.fonts.regular = 11;
        original.fonts.sidebar = 18;
        preferences::project_presentation(view, original);
        view.invoke_choose_settings_category(2);
        render(view);

        let size = accessible(view, "Regular text and icons");
        assert_eq!(size.accessible_string_property(Property::Value).as_deref(), Some("18"));
        assert_eq!(view.get_song_font_size(), 18.);
        assert_eq!(preferences::read_presentation(view), original);

        let sidebar_width = view.get_sidebar_label_width();
        size.accessible_action(&Action::SetValue("28".into()));
        render(view);
        assert_eq!(view.get_song_font_size(), 28.);
        assert!(view.get_sidebar_label_width() > sidebar_width);

        let saved = preferences::read_presentation(view);
        assert_eq!(saved.fonts.regular, 28);
        assert_eq!(saved.fonts.sidebar, 28);
        assert_eq!(saved.fonts.large, original.fonts.large);
        assert_eq!(saved.fonts.current_lyric, original.fonts.current_lyric);
        assert_eq!(saved.fonts.other_lyrics, original.fonts.other_lyrics);

        preferences::project_presentation(view, original);
        let restored = serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap();
        preferences::project_presentation(view, restored);
        render(view);
        assert_eq!(size.accessible_string_property(Property::Value).as_deref(), Some("28"));
        assert_eq!(preferences::read_presentation(view), saved);
    });
}

#[test]
fn settings_interactions_text_size_defaults_and_clamp() {
    use slint::platform::{Key, WindowEvent};
    use slint::private_unstable_api::re_exports::{
        AccessibilityAction as Action, AccessibleStringProperty as Property,
    };

    notice_window(|view| {
        view.invoke_choose_settings_category(2);
        render(view);
        assert_eq!(view.get_volume_level(), 60.);

        let rows = [
            ("Large text (titles)", "20", "10", "40"),
            ("Regular text and icons", "14", "10", "40"),
            ("Current lyric", "22", "13", "64"),
            ("Other lyrics", "18", "12", "63"),
            ("Active lyric opacity (%)", "100", "10", "100"),
            ("Other lyric opacity (%)", "70", "10", "100"),
            ("Resume lyric follow after (seconds)", "5", "1", "30"),
        ];
        for (index, (label, initial, _, _)) in rows.into_iter().enumerate() {
            view.invoke_focus_settings_field(index as i32);
            render(view);
            assert_eq!(
                accessible(view, label).accessible_string_property(Property::Value).as_deref(),
                Some(initial),
                "{label}",
            );
        }
        for (index, (label, _, minimum, maximum)) in rows.into_iter().enumerate() {
            view.invoke_focus_settings_field(index as i32);
            render(view);
            let row = accessible(view, label);
            let shown = || row.accessible_string_property(Property::Value);
            for (typed, expected) in [("-100", minimum), ("1000", maximum)] {
                row.accessible_action(&Action::SetValue(typed.into()));
                assert_eq!(shown().as_deref(), Some(expected), "{label}");
            }
            render(view);
        }

        for (digits, commit, expected) in [
            ("5", Key::Return, 10),
            ("99", Key::Tab, 40),
            ("15", Key::Return, 15),
        ] {
            view.invoke_focus_settings_field(0);
            render(view);
            let title = accessible(view, "Large text (titles)");
            title.accessible_action(&Action::SetSelectionOffsets(0, 2));
            for digit in digits.chars() {
                let text = slint::SharedString::from(digit.to_string());
                view.window().dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
                view.window().dispatch_event(WindowEvent::KeyReleased { text });
                render(view);
            }
            key(view, commit);
            render(view);
            assert_eq!(view.get_large_font_size(), expected, "typed {digits}");
            assert_eq!(
                title.accessible_string_property(Property::Value).as_deref(),
                Some(expected.to_string().as_str()),
            );
        }
        preferences::read_presentation(view).validate().unwrap();
    });
}

#[test]
fn settings_interactions_clamped_lyric_numbers_keep_display_and_persisted_owner_equal() {
    use slint::private_unstable_api::re_exports::{AccessibilityAction as Action, AccessibleStringProperty as Property};
    notice_window(|view| {
        view.invoke_choose_settings_category(2);
        view.set_current_lyric_size(13);
        view.set_other_lyrics_size(12);
        render(view);
        let current = accessible(view, "Current lyric");
        current.accessible_action(&Action::SetValue("12".into()));
        assert_eq!(view.get_current_lyric_size(), 13);
        assert_eq!(current.accessible_string_property(Property::Value).as_deref(), Some("13"));
        view.set_current_lyric_size(64);
        view.set_other_lyrics_size(63);
        let other = accessible(view, "Other lyrics");
        other.accessible_action(&Action::SetValue("64".into()));
        assert_eq!(view.get_other_lyrics_size(), 63);
        assert_eq!(other.accessible_string_property(Property::Value).as_deref(), Some("63"));
        view.set_current_lyric_size(40);
        view.set_other_lyrics_size(20);
        render(view);
        assert_eq!(current.accessible_string_property(Property::Value).as_deref(), Some("40"));
        assert_eq!(other.accessible_string_property(Property::Value).as_deref(), Some("20"));
        // Owner changes can return to the prior value before changed callbacks
        // run. The accepted leaf edit still has to converge to that last owner.
        current.accessible_action(&Action::SetValue("45".into()));
        view.set_current_lyric_size(40);
        render(view);
        assert_eq!(current.accessible_string_property(Property::Value).as_deref(), Some("40"));
        preferences::read_presentation(view).validate().unwrap();
    });
}

#[test]
fn settings_interactions_sampled_preferences_survive_original_owner_close_and_reload() {
    use kouphonic::{application::{Application, ApplicationState}, settings::{self, Settings, WindowGeometry}, storage::AppPaths};
    notice_window(|view| {
        // A fresh synthetic installation is retained with the validation record.
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("local-private/verification/settings-interactions/installations")
            .join(format!("presentation-{}-{} 音楽", std::process::id(),
                std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(&root).unwrap();
        let executable = root.join("Kouphonic.exe");
        std::fs::write(&executable, b"Synthetic installation marker; not an executable").unwrap();
        let paths = AppPaths::from_executable(&executable).unwrap();
        let mut original = Settings::default();
        original.presentation.fonts.current_lyric = 13;
        original.presentation.fonts.other_lyrics = 12;
        original.presentation.workspace.ratios[11] = 0.64;
        settings::save_settings(&paths, &original).unwrap();
        let app = Application::start_at(paths.clone()).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            if app.snapshot().is_some_and(|s| s.state == ApplicationState::Ready) { break; }
            assert!(std::time::Instant::now() < deadline, "original application ready");
            std::thread::sleep(Duration::from_millis(2));
        }
        preferences::project_presentation(view, app.snapshot().unwrap().presentation);
        preferences::register_preferences(view);
        view.invoke_threshold_edited(1, "1100".into());
        view.invoke_ratio_edited(12, 0.82);
        view.set_lyric_active_opacity(85);
        view.set_lyric_inactive_opacity(45);
        view.set_lyric_follow_seconds(7);
        view.invoke_choose_settings_category(2);
        render(view);
        use slint::private_unstable_api::re_exports::AccessibilityAction as Action;
        accessible(view, "Current lyric").accessible_action(&Action::SetValue("12".into()));
        let expected = preferences::read_presentation(view);
        expected.validate().unwrap();
        preferences::save_presentation_sample(&app, view, &Cell::new(WindowGeometry::default()));
        app.request_close();
        app.join().unwrap();
        let saved = settings::load_settings(&paths).unwrap();
        assert_eq!(saved.presentation, expected);
        assert_eq!(saved.presentation.fonts.current_lyric, 13);
        assert_eq!(saved.presentation.workspace.ratios[11], 0.64);
        assert_eq!(saved.lyrics.active_opacity, 85);
        assert_eq!(saved.lyrics.inactive_opacity, 45);
        assert_eq!(saved.lyrics.follow_inactivity_seconds, 7);
        assert_eq!(saved.metadata, original.metadata);
        assert_eq!(saved.audio, original.audio);
        assert_eq!(saved.eq, original.eq);
        assert_eq!(saved.playback, original.playback);
    });
}

fn accessible(view: &impl ComponentHandle, label: &str) -> slint::private_unstable_api::re_exports::ItemRc {
    accessible_matching(view,label,false)
}
fn accessible_matching(view: &impl ComponentHandle, label: &str, enabled_only: bool) -> slint::private_unstable_api::re_exports::ItemRc {
    use slint::private_unstable_api::re_exports::{AccessibleStringProperty, ItemRc, WindowInner};
    let mut pending = vec![ItemRc::new_root(
        WindowInner::from_pub(view.window()).component(),
    )];
    let mut found = Vec::new();
    while let Some(item) = pending.pop() {
        if item.is_accessible()
            && !item.supported_accessibility_actions().is_empty()
            && item.is_visible()
            && (!enabled_only || item.accessible_string_property(AccessibleStringProperty::Enabled).as_deref() == Some("true"))
            && item
                .accessible_string_property(AccessibleStringProperty::Label)
                .as_deref()
                == Some(label)
        {
            found.push(item.clone());
        }
        let mut child = item.first_child();
        while let Some(item) = child {
            child = item.next_sibling();
            pending.push(item);
        }
    }
    assert_eq!(found.len(), 1, "one visible control: {label}");
    found.pop().unwrap()
}

fn rect(item: &slint::private_unstable_api::re_exports::ItemRc) -> (f32, f32, f32, f32) {
    let geometry = item.geometry();
    let origin = item.map_to_window(geometry.origin);
    (origin.x, origin.y, geometry.size.width, geometry.size.height)
}

#[test]
fn regular_text_size_scales_overview_and_song_footer_icons() {
    use i_slint_core::items::{ClippedImage, ImageItem};
    use slint::private_unstable_api::re_exports::ItemRc;
    use std::ops::ControlFlow;

    fn icon(button: &ItemRc) -> ItemRc {
        button
            .visit_descendants(|item| {
                if item.is_visible()
                    && (item.downcast::<ImageItem>().is_some()
                        || item.downcast::<ClippedImage>().is_some())
                {
                    return ControlFlow::Break(item.clone());
                }
                ControlFlow::Continue(())
            })
            .expect("action button has a visible icon")
    }

    notice_window(|view| {
        view.set_fields_available(true);
        view.set_field_actions_current(true);
        view.set_group_field_token("2".into());
        view.set_group_field_label("Artists".into());
        view.set_group_scope("scope".into());
        view.set_group_display("page".into());
        view.set_group_values(slint::ModelRc::new(slint::VecModel::from(vec![GroupValueRow {
            token: "artist".into(),
            label: "Synthetic Artist".into(),
            count: "1".into(),
            ..Default::default()
        }])));

        let overview_labels = [
            "Add Synthetic Artist to a destination",
            "Play Synthetic Artist",
            "Shuffle Synthetic Artist",
            "Add checked items to a destination",
            "Play checked items",
            "Shuffle checked items",
        ];
        let song_labels = [
            "Add checked songs to a destination",
            "Play checked songs",
            "Shuffle checked songs",
        ];
        for (section, labels) in [(5, &overview_labels[..]), (0, &song_labels[..])] {
            view.invoke_navigate(section);
            let mut previous_sizes = vec![0.; labels.len()];
            for font in [10., 12., 14., 24., 40.] {
                view.set_song_font_size(font);
                render(view);
                for (label, previous_size) in labels.iter().zip(&mut previous_sizes) {
                    let button = accessible(view, label);
                    let (x, y, w, h) = rect(&button);
                    let (ix, iy, iw, ih) = rect(&icon(&button));
                    assert!(iw > *previous_size, "{label} at {font}: {iw} <= {previous_size}");
                    assert!(iw < w && ih < h, "{label} at {font}: icon fits");
                    assert!((ix + iw / 2. - x - w / 2.).abs() < 0.5, "{label} is horizontally centered");
                    assert!((iy + ih / 2. - y - h / 2.).abs() < 0.5, "{label} is vertically centered");
                    *previous_size = iw;
                }
            }
        }
    });
}

fn click(view: &impl ComponentHandle, x: f32, y: f32) {
    use slint::platform::{PointerEventButton, WindowEvent};
    let position = slint::LogicalPosition::new(x, y);
    view.window().dispatch_event(WindowEvent::PointerMoved { position });
    view.window().dispatch_event(WindowEvent::PointerPressed { position, button: PointerEventButton::Left });
    view.window().dispatch_event(WindowEvent::PointerReleased { position, button: PointerEventButton::Left });
    render(view);
}

#[test]
fn settings_interactions_autoplay_checkbox_tracks_the_saved_projection() {
    use i_slint_core::items::AccessibleRole;
    use slint::private_unstable_api::re_exports::{
        AccessibilityAction, AccessibleStringProperty, ComplexText, ItemRc, SimpleText, WindowInner,
    };
    use std::ops::ControlFlow;
    notice_window(|view| {
        view.set_queue_available(true);
        view.invoke_choose_settings_category(4);
        render(view);
        view.invoke_focus_settings_field(0);
        render(view);
        assert_eq!(view.get_settings_focused_field(), 0);
        key(view, slint::platform::Key::Tab);
        render(view);
        assert_eq!(view.get_settings_focused_field(), 1);
        let autoplay = accessible(view, "Autoplay on startup");
        assert_eq!(autoplay.accessible_role(), AccessibleRole::Checkbox);

        let root = ItemRc::new_root(WindowInner::from_pub(view.window()).component());
        let label = root
            .visit_descendants(|item| {
                let text = item.downcast::<SimpleText>().map(|text| text.as_pin_ref().text())
                    .or_else(|| item.downcast::<ComplexText>().map(|text| text.as_pin_ref().text()));
                if item.is_visible() && text.as_deref() == Some("Autoplay on startup") {
                    return ControlFlow::Break(item.clone());
                }
                ControlFlow::Continue(())
            })
            .expect("visible autoplay label");
        for font in [10., 12., 14., 40.] {
            view.set_song_font_size(font);
            render(view);
            let (_, check_y, _, check_height) = rect(&autoplay);
            let (_, label_y, _, label_height) = rect(&label);
            assert!((check_y + check_height / 2. - label_y - label_height / 2.).abs() < 0.5, "autoplay at {font}");
        }
        view.set_song_font_size(14.);
        render(view);

        let requests = Rc::new(RefCell::new(Vec::new()));
        let recorded = requests.clone();
        view.on_autoplay_requested(move |checked| recorded.borrow_mut().push(checked));
        let checked = || autoplay.accessible_string_property(AccessibleStringProperty::Checked);
        key(view, slint::platform::Key::Space);
        render(view);
        assert_eq!(*requests.borrow(), [true]);
        assert_eq!(checked().as_deref(), Some("false"));

        view.set_autoplay(true);
        render(view);
        assert_eq!(checked().as_deref(), Some("true"));
        view.set_playback_preferences_pending(true);
        render(view);
        autoplay.accessible_action(&AccessibilityAction::Default);
        assert_eq!(*requests.borrow(), [true]);

        view.set_playback_preferences_pending(false);
        render(view);
        autoplay.accessible_action(&AccessibilityAction::Default);
        assert_eq!(*requests.borrow(), [true, false]);
        snapshot(view, "application-autoplay.png");
        view.invoke_choose_settings_category(1);
        render(view);
        assert!(!autoplay.is_visible());
    });
}

#[test]
fn settings_interactions_audio_rate_commits_on_enter_and_focus_loss() {
    notice_window(|view| {
        use slint::platform::Key;
        use slint::private_unstable_api::re_exports::{AccessibilityAction as Action, AccessibleStringProperty as Property};
        view.set_song_font_size(40.);
        view.set_rail_choice(1);
        view.set_audio_exclusive(true);
        view.set_audio_fixed(true);
        view.set_audio_rate("48000".into());
        view.invoke_choose_settings_category(1);
        view.window().set_size(slint::LogicalSize::new(624., 700.));
        render(view);

        let edits = Rc::new(RefCell::new(Vec::new()));
        let captured = edits.clone();
        let weak = view.as_weak();
        view.on_audio_edit(move |field, value| {
            assert_eq!(field, 5);
            captured.borrow_mut().push(value.clone());
            weak.upgrade().unwrap().set_audio_rate(value);
        });
        for (index, (value, commit)) in [("96000", Key::Return), ("192000", Key::Tab)].into_iter().enumerate() {
            view.invoke_focus_settings_rate();
            render(view);
            let rate = accessible(view, "Exclusive fixed rate in Hz");
            rate.accessible_action(&Action::SetValue(value.into()));
            assert_eq!(edits.borrow().len(), index, "typing is provisional");
            key(view, commit);
            render(view);
            assert_eq!(edits.borrow().len(), index + 1);
            assert_eq!(view.get_audio_rate(), value);
            assert_eq!(rate.accessible_string_property(Property::Value).as_deref(), Some(value));
        }
        assert_eq!(view.get_settings_focused_field(), 5);
        view.invoke_focus_settings_rate();
        render(view);
        let rate = accessible(view, "Exclusive fixed rate in Hz");
        rate.accessible_action(&Action::SetValue("176400".into()));
        view.set_eq_visible(true);
        render(view);
        assert_eq!(edits.borrow().len(), 3, "opening a modal commits the original focused draft");
        assert_eq!(view.get_audio_rate(), "176400");
        rate.accessible_action(&Action::SetValue("384000".into()));
        assert_eq!(edits.borrow().len(), 3, "a cached disabled input cannot submit");
        assert_eq!(rate.accessible_string_property(Property::Value).as_deref(), Some("176400"));
    });
}

#[test]
fn settings_interactions_workspace_fields_shrink_before_stacking() {
    notice_window(|view| {
        preferences::project_presentation(view, Default::default());
        preferences::register_preferences(view);
        view.set_minimum_client_width(280.);
        view.set_song_font_size(14.);
        view.invoke_choose_settings_category(3);
        let labels = [
            "Stacked → Split: Aspect ratio",
            "Stacked → Split: Minimum width",
            "Split → Single row: Aspect ratio",
            "Split → Single row: Minimum width",
        ];
        let fields = || labels.map(|label| rect(&accessible(view, label)));
        view.window().set_size(slint::LogicalSize::new(1000., 800.));
        render(view);
        let wide = fields();
        view.window().set_size(slint::LogicalSize::new(624., 800.));
        render(view);
        let narrow = fields();
        assert!(narrow[0].2 < wide[0].2);
        for row in narrow.chunks_exact(2) {
            assert!((row[0].1 - row[1].1).abs() < 1.);
            assert!(row[0].0 + row[0].2 < row[1].0);
        }
        snapshot(view, "workspace-transitions-grid.png");

        view.invoke_focus_settings_field(2);
        render(view);
        view.window().set_size(slint::LogicalSize::new(280., 1000.));
        render(view);
        snapshot(view, "workspace-transitions-stacked.png");
        assert_eq!(view.get_settings_focused_field(), 2);
        key(view, slint::platform::Key::Tab);
        render(view);
        assert_eq!(view.get_settings_focused_field(), 3);
        let stacked: [_; 4] = std::array::from_fn(|index| {
            view.invoke_focus_settings_field(index as i32 + 1);
            render(view);
            let (x, y, width, height) = rect(&accessible(view, labels[index]));
            (x, y - view.get_settings_scroll_y(), width, height)
        });
        for pair in stacked.windows(2) {
            assert!((pair[0].0 - pair[1].0).abs() < 1.);
            assert!(pair[0].1 + pair[0].3 < pair[1].1);
        }
    });
}

#[test]
fn delimiter_add_reflows_without_losing_its_action_or_font() {
    use slint::private_unstable_api::re_exports::AccessibilityAction;
    platform();
    let view = DelimiterLayoutProbe::new().unwrap();
    let calls = Rc::new(RefCell::new(Vec::new()));
    let sink = calls.clone();
    view.on_activated(move |action| sink.borrow_mut().push(action.to_string()));
    for (width, font) in [(624., 14.), (320., 14.), (624., 40.), (220., 40.)] {
        view.window().set_size(slint::LogicalSize::new(width, 1800.));
        view.set_size(font);
        render(&view);
        let add = accessible(&view, "Add delimiter");
        let (x, y, w, h) = rect(&add);
        assert!(x >= 0. && x + w <= width + 1. && h >= font && y + h <= 1800.);
        add.accessible_action(&AccessibilityAction::Default);
        assert_eq!(&*calls.borrow(), &["add:revision-1"]);
        calls.borrow_mut().clear();
    }
}

#[test]
fn library_headings_follow_title_typography_and_share_section_spacing() {
    use slint::private_unstable_api::re_exports::{ComplexText, ItemRc, SimpleText, WindowInner};
    use std::ops::ControlFlow;
    notice_window(|view| {
        view.invoke_choose_settings_category(0);
        view.window().set_size(slint::LogicalSize::new(1280., 2400.));
        let names = ["Value delimiters", "Refresh all registrations and metadata", "Thumbnail cache", "Artwork card"];
        // Give the maintenance button a different label from its heading.
        view.set_maintenance_active("running".into());
        let previous = [
            "Use same-folder lyrics files (.lrc / .txt)", "Add delimiter", "Cancel", "Delete cached thumbnails",
        ];
        for size in [10, 40] {
            view.set_large_font_size(size);
            render(view);
            let root = ItemRc::new_root(WindowInner::from_pub(view.window()).component());
            let mut headings = [None; 4];
            root.visit_descendants(|item| {
                let text = if let Some(t) = item.downcast::<SimpleText>() {
                    Some((t.as_pin_ref().text(), t.as_pin_ref().font_size().get()))
                } else {
                    item.downcast::<ComplexText>().map(|t| {
                        (t.as_pin_ref().text(), t.as_pin_ref().font_size().get())
                    })
                };
                if let Some((label, font)) = text
                    && item.is_visible()
                    && let Some(i) = names.iter().position(|name| *name == label.as_str())
                {
                    assert_eq!(font, size as f32);
                    headings[i] = Some(rect(&item).1);
                }
                ControlFlow::<()>::Continue(())
            });
            for (i, previous) in previous.iter().enumerate() {
                let (_, y, _, height) = rect(&accessible(view, previous));
                // The checkbox is centered in the SettingsCheck row.
                let bottom = if i == 0 { y + (height + height.max(32.)) / 2. } else { y + height };
                let gap = headings[i].expect(names[i]) - bottom;
                assert!((gap - 16.).abs() < 0.5, "{} gap {gap}", names[i]);
            }
        }
    });
}

#[test]
fn delimiter_delete_confirmation_cancels_and_rejects_stale_rows() {
    use slint::platform::{Key, WindowEvent};
    use slint::private_unstable_api::re_exports::{AccessibilityAction, AccessibleStringProperty, WindowInner};
    notice_window(|view| {
        view.invoke_choose_settings_category(0);
        view.set_field_delimiter_revision("delimiters-1".into());
        view.set_field_delimiters(slint::ModelRc::new(slint::VecModel::from(vec![
            DelimiterDraft { token: "1".into(), text: ";".into() },
        ])));
        let calls = Rc::new(RefCell::new(Vec::new()));
        let sink = calls.clone();
        view.on_delimiter_removed(move |token, revision| sink.borrow_mut().push((token, revision)));
        render(view);
        view.invoke_focus_delimiter_row(0);
        render(view);
        let delete = accessible(view, "Delete delimiter 1");
        delete.accessible_action(&AccessibilityAction::Default);
        render(view);
        let focus = || WindowInner::from_pub(view.window()).focus_item.borrow().upgrade().unwrap();
        let (_, cancel_y, cancel_w, _) = rect(&accessible_matching(view, "Cancel", true));
        let confirm = accessible_matching(view, "Delete delimiter", true);
        let (_, confirm_y, confirm_w, _) = rect(&confirm);
        assert_eq!(cancel_y, confirm_y);
        assert!(cancel_w > 0. && confirm_w > 0.);
        let initial_focus = focus();
        key(view, Key::Tab);
        assert_ne!(focus(), initial_focus);
        key(view, Key::Tab);
        assert_eq!(focus(), initial_focus);
        key(view, Key::Escape);
        render(view);
        assert!(!view.get_table_modal_blocked());
        assert!(calls.borrow().is_empty());
        for (key, expected) in [(Key::Space, 0), (Key::Return, 1)] {
            delete.accessible_action(&AccessibilityAction::Default);
            render(view);
            let text: slint::SharedString = key.into();
            view.window().dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
            render(view);
            view.window().dispatch_event(WindowEvent::KeyPressRepeated { text: text.clone() });
            view.window().dispatch_event(WindowEvent::KeyReleased { text });
            render(view);
            assert!(!view.get_table_modal_blocked());
            assert_eq!(calls.borrow().len(), expected);
        }
        assert_eq!(*calls.borrow(), [("1".into(), "delimiters-1".into())]);
        calls.borrow_mut().clear();

        view.invoke_choose_settings_category(2);
        render(view);
        assert_eq!(delete.accessible_string_property(AccessibleStringProperty::Enabled).as_deref(), Some("false"));
        delete.accessible_action(&AccessibilityAction::Default);
        render(view);
        assert!(!view.get_table_modal_blocked());
        view.invoke_choose_settings_category(0);
        render(view);

        delete.accessible_action(&AccessibilityAction::Default);
        render(view);
        view.set_field_delimiter_revision("delimiters-2".into());
        render(view);
        confirm.accessible_action(&AccessibilityAction::Default);
        assert!(calls.borrow().is_empty());
        assert!(!view.get_table_modal_blocked());

        delete.accessible_action(&AccessibilityAction::Default);
        render(view);
        accessible_matching(view, "Delete delimiter", true).accessible_action(&AccessibilityAction::Default);
        render(view);
        assert!(!view.get_table_modal_blocked());
        assert_eq!(*calls.borrow(), [("1".into(), "delimiters-2".into())]);
    });
}

#[test]
fn category_surface_follows_the_button_grid_at_single_and_wrapped_rows() {
    notice_window(|view| {
        view.set_color_theme_index(2);
        for width in [1280., 624.] {
            view.window().set_size(slint::LogicalSize::new(width, 800.));
            render(view);
            let boxes = ["Library", "Playback", "Appearance", "Layout", "Application", "About"]
                .map(|label| rect(&accessible(view, &format!("{label} settings"))));
            let left = boxes.iter().map(|b| b.0).fold(f32::INFINITY, f32::min);
            let top = boxes.iter().map(|b| b.1).fold(f32::INFINITY, f32::min);
            let right = boxes.iter().map(|b| b.0 + b.2).fold(0., f32::max);
            let bottom = boxes.iter().map(|b| b.1 + b.3).fold(0., f32::max);
            assert!((right - (width - 20.)).abs() < 1., "category grid uses available width: {boxes:?}");
            if width == 624. {
                assert_eq!(boxes[0].1, boxes[2].1);
                assert_eq!(boxes[3].1, boxes[5].1);
                assert!(boxes[3].1 > boxes[0].1, "minimum width uses 3+3 rows");
            }
            let shot = view.window().take_snapshot().unwrap();
            let pixel = |x:f32,y:f32| {
                let at = ((y as u32 * shot.width() + x as u32) * 4) as usize;
                &shot.as_bytes()[at..at + 3]
            };
            for (x, y) in [(left - 4.,top - 4.), (right + 4.,top - 4.), (left - 4.,bottom + 4.)] {
                assert_eq!(pixel(x,y), &[44,43,44], "surface inset at width {width}");
            }
            assert_eq!(pixel(right + 10.,top - 4.), &[33,32,33], "surface ends after the actual grid");
            assert!((view.get_settings_navigation_height() - (bottom - top + 16.)).abs() < 1.);
            snapshot(view, &format!("category-grid-{width}.png"));
        }
        view.set_song_font_size(40.);
        view.window().set_size(slint::LogicalSize::new(624., 441.));
        render(view);
        for index in 0..6 {
            view.invoke_focus_settings_category_index(index);
            render(view);
            let label = ["Library", "Playback", "Appearance", "Layout", "Application", "About"][index as usize];
            let (_, y, _, height) = rect(&accessible(view, &format!("{label} settings")));
            // A complete large-font button fits the inset navigation viewport.
            assert!(height + 16. <= view.get_settings_navigation_height() + 1.);
            assert!(y >= 20. && y + height <= 12. + view.get_settings_navigation_height() - 8. + 1.);
        }
        snapshot(view, "category-grid-624x441-font40.png");
    });
}

#[test]
fn settings_source_popup_keeps_list_extent_and_captures_cancel_and_confirm() {
    notice_window(|view| {
        view.invoke_choose_settings_category(0);
        view.set_source_total(2);
        view.set_source_catalog("catalog-1".into());
        view.set_source_rows_catalog("catalog-1".into());
        view.set_source_rows(slint::ModelRc::new(slint::VecModel::from(vec![
            SourceRow { id:"source-1".into(), request:"request-1".into(), path:"D:\\Generated\\音楽".into(), name:"音楽".into(), kind:"Folder".into(), details:"Ready · 2 tracks".into() },
            SourceRow { id:"source-2".into(), request:"request-2".into(), path:"D:\\Generated\\other".into(), name:"other".into(), kind:"Folder".into(), details:"Ready · 0 tracks".into() },
        ])));
        view.window().set_size(slint::LogicalSize::new(624., 700.));
        render(view);
        let first = rect(&accessible(view,"Remove source D:\\Generated\\音楽"));
        let second = rect(&accessible(view,"Remove source D:\\Generated\\other"));
        assert!(second.1 - first.1 < 132., "registered folders use compact rows");
        let outcomes = Rc::new(RefCell::new(Vec::new()));
        let sink = outcomes.clone();
        let weak = view.as_weak();
        view.on_source_cancel(move |token| { sink.borrow_mut().push(format!("cancel:{token}")); weak.unwrap().set_source_confirm_open(false); });
        let sink = outcomes.clone();
        let weak = view.as_weak();
        view.on_source_confirm(move |token| { sink.borrow_mut().push(format!("confirm:{token}")); weak.unwrap().set_source_confirm_open(false); });
        view.set_source_confirm_path("D:\\Generated\\音楽".into());
        view.set_source_confirm_token("confirmation-1".into());
        view.set_source_confirm_open(true);
        render(view);
        assert_eq!(rect(&accessible(view,"Remove source D:\\Generated\\音楽")),first,"popup preserves underlying source geometry");
        let cancel = rect(&accessible(view,"Cancel"));
        let remove = rect(&accessible(view,"Remove source"));
        assert_eq!(cancel.1,remove.1);
        snapshot(view,"source-removal-popup.png");
        click(view,2.,2.);
        assert!(!view.get_source_confirm_open());
        assert_eq!(&*outcomes.borrow(),&["cancel:confirmation-1"]);
        view.set_source_confirm_token("confirmation-2".into());
        view.set_source_confirm_open(true);
        render(view);
        key(view,slint::platform::Key::Tab);
        key(view,slint::platform::Key::Return);
        render(view);
        assert_eq!(&*outcomes.borrow(),&["cancel:confirmation-1","confirm:confirmation-2"]);
        assert_eq!(view.get_source_total(),2,"UI submits intent; membership remains owner-controlled");
    });
}

#[test]
fn details_width_sample_covers_the_page_and_bounds_distinct_unicode_lines() {
    let long_value = "  音楽と録音情報".repeat(30);
    let mut page = vec!["No value on this page.".to_owned(); 20];
    page.push(long_value.clone());
    page.push(long_value);
    page.extend((0..24).map(|index| format!("  Native occurrence {index} with source provenance")));
    page.extend(std::iter::repeat_n("Short tail".to_owned(), 12));
    let sample = details_width::sample(&page.join("\n"));
    assert_eq!(sample.row_count(), 12);
    let first = sample.row_data(0).unwrap();
    assert!(first.starts_with("  音楽と録音情報"));
    assert_eq!(first.chars().count(), 160);
    assert_eq!(sample.iter().filter(|line| *line == first).count(), 1);
    assert!(sample.iter().any(|line| line.contains("Native occurrence")));
}

#[test]
fn field_editor_and_details_width_stays_usable_and_stable() {
    use slint::private_unstable_api::re_exports::{AccessibleStringProperty, ItemRc, WindowInner};
    use slint::{ModelRc, SharedString};
    use std::ops::ControlFlow;

    notice_window(|view| {
        view.invoke_choose_settings_category(0);
        view.set_minimum_client_width(520.);
        let field_width = || {
            let root = ItemRc::new_root(WindowInner::from_pub(view.window()).component());
            root.visit_descendants(|item| {
                if item.is_visible()
                    && item.accessible_string_property(AccessibleStringProperty::Label).as_deref() == Some("Edit library field")
                {
                    return ControlFlow::Break(item.geometry().size.width);
                }
                ControlFlow::Continue(())
            }).expect("visible field editor")
        };
        for font in [14., 40.] {
            view.set_song_font_size(font);
            view.window().set_size(slint::LogicalSize::new(1000., 700.));
            view.set_field_popup(true);
            render(view);
            let editor_width = field_width();
            assert!((520. ..=760.).contains(&editor_width), "field width at {font}px: {editor_width}");
            view.set_field_name("Long field name 音楽".repeat(4).into());
            render(view);
            assert_eq!(field_width(), editor_width);

            view.window().set_size(slint::LogicalSize::new(520., 700.));
            render(view);
            assert_eq!(field_width(), 448.);
            view.set_field_popup(false);

            view.window().set_size(slint::LogicalSize::new(1000., 700.));
            view.invoke_show_information_popup();
            view.set_metadata_details_wrap_text(ModelRc::from([
                SharedString::from("A generated recording title with several words to display intact"),
                SharedString::from("  Saved native source and adapter for the selected detail value"),
            ]));
            render(view);
            let details_width = || rect(&accessible(view, "Close details")).2;
            let first_page_width = details_width();
            assert!((400. ..=720.).contains(&first_page_width), "Details close width at {font}px: {first_page_width}");
            view.set_metadata_details_pending(true);
            view.set_metadata_details_values("Different selected metadata 音楽".repeat(100).into());
            render(view);
            assert_eq!(details_width(), first_page_width);
            view.set_metadata_details_pending(false);
            view.invoke_dismiss_information_popup();
            render(view);
            assert_eq!(view.get_metadata_details_wrap_text().row_count(), 0);
        }
    });
}

#[test]
fn source_popup_measures_explanation_and_wraps_only_within_the_width_budget() {
    use slint::private_unstable_api::re_exports::{ComplexText, ItemRc, SimpleText, WindowInner};
    use std::ops::ControlFlow;

    notice_window(|view| {
        const PATH: &str = "D:\\Generated\\音楽";
        const WARNING: &str = "Music files will not be deleted. Tracks shared with other sources remain. Playback stops if the current track loses its last source.";
        view.invoke_choose_settings_category(0);
        view.set_source_confirm_path(PATH.into());
        view.set_source_confirm_token("source-width".into());
        view.set_source_confirm_open(true);

        let bounds = |value: &str| {
            let root = ItemRc::new_root(WindowInner::from_pub(view.window()).component());
            root.visit_descendants(|item| {
                let text = item.downcast::<SimpleText>().map(|text| text.as_pin_ref().text())
                    .or_else(|| item.downcast::<ComplexText>().map(|text| text.as_pin_ref().text()));
                if item.is_visible() && text.as_deref() == Some(value) {
                    return ControlFlow::Break(rect(item));
                }
                ControlFlow::Continue(())
            }).expect("visible source confirmation text")
        };

        view.window().set_size(slint::LogicalSize::new(624., 700.));
        render(view);
        let (_, _, narrow_body, wrapped_height) = bounds(WARNING);
        let narrow_panel = narrow_body + 40.;
        assert!((290. ..=421.).contains(&narrow_panel), "compact surface width: {narrow_panel}");
        assert!(wrapped_height > bounds(PATH).3);
        let (cancel_x, _, _, _) = rect(&accessible_matching(view, "Cancel", true));
        let inset = (narrow_panel * 0.05).clamp(8., 20.);
        assert!((cancel_x - ((624. - narrow_panel) / 2. + inset)).abs() < 0.5);

        view.window().set_size(slint::LogicalSize::new(2400., 700.));
        render(view);
        let (_, _, wide_body, unwrapped_height) = bounds(WARNING);
        assert!((unwrapped_height - bounds(PATH).3).abs() < 0.5, "the explanation fits one line");
        assert!(wide_body > narrow_body && wide_body + 40. <= 880.);
        snapshot(view, "source-removal-popup-wide.png");

        let long_path = format!("D:\\Generated\\{}\\音楽", "Archived records ".repeat(30));
        view.set_source_confirm_path(long_path.clone().into());
        render(view);
        assert!(bounds(WARNING).2 + 40. <= 880.);
        assert!(bounds(&long_path).3 > unwrapped_height);
    });
}

#[test]
fn source_popup_outside_pointer_requires_matching_press_release_and_opening() {
    use slint::platform::{PointerEventButton as Button, WindowEvent};

    notice_window(|view| {
        view.invoke_choose_settings_category(0);
        view.set_source_confirm_path("D:\\Synthetic\\Music".into());
        view.set_source_confirm_token("first".into());
        view.set_source_confirm_open(true);
        let seen = Rc::new(RefCell::new(Vec::new()));
        let sink = seen.clone();
        let weak = view.as_weak();
        view.on_source_cancel(move |token| {
            sink.borrow_mut().push(token);
            weak.upgrade().unwrap().set_source_confirm_open(false);
        });
        render(view);

        let (x, y, width, height) = rect(&accessible_matching(view, "Cancel", true));
        let inside = slint::LogicalPosition::new(x + width / 2., y + height / 2.);
        let outside = slint::LogicalPosition::new(2., 350.);
        let press = |position, button| view.window().dispatch_event(WindowEvent::PointerPressed { position, button });
        let release = |position, button| view.window().dispatch_event(WindowEvent::PointerReleased { position, button });
        press(outside, Button::Left);
        release(inside, Button::Left);
        assert!(view.get_source_confirm_open());
        press(inside, Button::Left);
        release(outside, Button::Left);
        assert!(view.get_source_confirm_open());
        press(outside, Button::Left);
        view.set_source_confirm_token("replacement".into());
        release(outside, Button::Left);
        assert!(view.get_source_confirm_open());
        press(outside, Button::Right);
        release(outside, Button::Right);
        assert!(!view.get_source_confirm_open());
        assert_eq!(seen.borrow().as_slice(), &["replacement"]);
    });
}

#[test]
fn playlist_create_keeps_its_draft_under_recovery_and_returns_focus_to_create() {
    use i_slint_core::item_tree::ParentItemTraversalMode;
    use slint::platform::Key;
    use slint::private_unstable_api::re_exports::{AccessibilityAction, WindowInner};

    notice_window(|view| {
        view.set_collections_available(true);
        view.set_playlist_dialog_revision("playlist-revision".into());
        view.invoke_navigate(1);
        let weak = view.as_weak();
        view.on_playlist_create(move || {
            weak.upgrade().unwrap().invoke_open_playlist_dialog(
                PlaylistDialogKind::Create, "".into(), "".into(), "".into(),
            );
        });
        render(view);
        let opener = accessible(view, "Create Playlist");
        opener.accessible_action(&AccessibilityAction::Default);
        render(view);
        let name = accessible(view, "Playlist name");
        name.accessible_action(&AccessibilityAction::SetValue("音楽 shelf".into()));
        assert_eq!(view.get_playlist_dialog_draft(), "音楽 shelf");

        view.set_collection_recovery_notice("Synthetic cleanup blocked".into());
        render(view);
        assert_eq!(view.get_playlist_dialog_draft(), "音楽 shelf");
        let cancel = accessible(view, "Cancel");
        cancel.accessible_action(&AccessibilityAction::Default);
        assert!(view.get_collection_recovery_visible());
        key(view, Key::Escape);
        render(view);
        assert!(view.get_collection_modal(), "the playlist dialog remains after recovery closes");
        assert_eq!(view.get_playlist_dialog_draft(), "音楽 shelf");
        key(view, Key::Escape);
        render(view);
        assert!(!view.get_collection_modal());
        let mut focus = WindowInner::from_pub(view.window()).focus_item.borrow().upgrade();
        while let Some(item) = focus {
            if item == opener { return; }
            focus = item.parent_item(ParentItemTraversalMode::StopAtPopups);
        }
        panic!("Cancel should return focus to Create Playlist");
    });
}

#[test]
fn recovery_with_a_retired_choice_tree_restores_a_live_field_editor() {
    use slint::platform::Key;
    use slint::private_unstable_api::re_exports::{AccessibilityAction, WindowInner};

    notice_window(|view| {
        view.invoke_choose_settings_category(0);
        view.set_field_popup(true);
        let weak = view.as_weak();
        view.on_field_cancel(move || weak.upgrade().unwrap().set_field_popup(false));
        render(view);
        let selector = accessible(view, "Field icon");
        selector.accessible_action(&AccessibilityAction::Default);
        render(view);
        let inner = WindowInner::from_pub(view.window());
        let retired_tree = inner.active_popups()[0].component.clone();
        view.set_collection_recovery_notice("Cover an open field choice".into());
        render(view);
        assert!(inner.active_popups().is_empty());
        assert!(view.get_collection_recovery_visible());
        key(view, Key::Escape);
        render(view);
        assert!(!view.get_collection_recovery_visible());
        assert!(view.get_field_popup());
        key(view, Key::Escape);
        render(view);
        assert!(!view.get_field_popup(), "the live editor owns Escape again");
        drop(retired_tree);
    });
}

#[test]
fn source_popup_starts_at_the_top_of_a_long_path_and_keeps_actions_fixed() {
    use i_slint_core::item_tree::ParentItemTraversalMode;
    use slint::private_unstable_api::re_exports::{ComplexText, Flickable, ItemRc, SimpleText, WindowInner};
    use std::ops::ControlFlow;

    notice_window(|view| {
        view.invoke_choose_settings_category(0);
        view.set_song_font_size(40.);
        view.window().set_size(slint::LogicalSize::new(624., 441.));
        render(view);
        let path = format!("D:\\Generated\\{}\\最後の曲.flac", "楽曲の保管先".repeat(70));
        view.set_source_confirm_path(path.clone().into());
        view.set_source_confirm_token("long-path".into());
        view.set_source_confirm_open(true);
        render(view);

        let root = ItemRc::new_root(WindowInner::from_pub(view.window()).component());
        let path_text = root.visit_descendants(|item| {
            let text = item.downcast::<SimpleText>().map(|text| text.as_pin_ref().text())
                .or_else(|| item.downcast::<ComplexText>().map(|text| text.as_pin_ref().text()));
            if item.is_visible() && text.as_deref() == Some(path.as_str()) {
                return ControlFlow::Break(item.clone());
            }
            ControlFlow::Continue(())
        }).expect("complete Unicode path");
        let (_, top, _, height) = rect(&path_text);
        let cancel = rect(&accessible_matching(view, "Cancel", true));
        let remove = rect(&accessible_matching(view, "Remove source", true));
        let focus = WindowInner::from_pub(view.window()).focus_item.borrow().upgrade().expect("Cancel focus");
        let viewport = std::iter::successors(Some(path_text.clone()), |item| {
            item.parent_item(ParentItemTraversalMode::StopAtPopups)
        }).find(|item| item.downcast::<Flickable>().is_some()).expect("scrollable path");
        let (_, viewport_top, _, viewport_height) = rect(&viewport);
        assert!(viewport_top + viewport_height <= cancel.1);
        assert!(top > 0. && top < cancel.1 && top + height > cancel.1);
        assert_eq!((cancel.1, cancel.3), (remove.1, remove.3));
        assert!(cancel.1 + cancel.3 < 441.);
        key(view, slint::platform::Key::PageDown);
        render(view);
        assert!(rect(&path_text).1 < top, "Page Down should move the path from {top}; focus {:?}, Cancel {cancel:?}", rect(&focus));
        assert_eq!(WindowInner::from_pub(view.window()).focus_item.borrow().upgrade(), Some(focus));
        key(view, slint::platform::Key::Home);
        render(view);
        assert_eq!(rect(&path_text).1, top);
        wheel(view, 312., top + 5., -1000.);
        render(view);
        assert!(rect(&path_text).1 < top, "the body can scroll to the rest of the path");
        assert_eq!(rect(&accessible_matching(view, "Cancel", true)), cancel);
        assert_eq!(rect(&accessible_matching(view, "Remove source", true)), remove);
    });
}

#[test]
fn song_menu_remove_action_fits_its_wrapped_label() {
    notice_window(|view| {
        view.set_section(4);
        view.set_table_scope("playlist-detail".into());
        view.set_table_display("playlist-detail-display".into());
        view.set_song_font_size(40.);
        view.set_minimum_client_width(340.);
        view.window().set_size(slint::LogicalSize::new(340., 620.));
        render(view);
        view.invoke_open_song_menu("capture".into(), false, 620., 437.);
        render(view);
        assert!(view.get_collection_modal());

        let add = rect(&accessible_matching(view, "Add Playlist", true));
        let remove_item = accessible_matching(view, "Remove from Playlist", true);
        let remove = rect(&remove_item);
        assert!(remove.3 > add.3, "wrapped Remove must size to its own text: {add:?}, {remove:?}");
        assert!(remove.0 + remove.2 <= 340. - 36.);
        assert!(remove.1 + remove.3 <= 620. - 8.);

        use slint::platform::{Key, WindowEvent};
        key(view, Key::Escape);
        view.set_minimum_client_height(180.);
        view.window().set_size(slint::LogicalSize::new(624., 180.));
        view.invoke_open_song_menu("capture-short".into(), false, 620., 176.);
        render(view);
        let close = accessible_matching(view, "Close", true);
        let close_rect = rect(&close);
        assert!(!remove_item.is_visible(), "the last menu item starts below the short viewport");
        view.window().dispatch_event(WindowEvent::KeyPressed { text: Key::Shift.into() });
        key(view, Key::Tab);
        key(view, Key::Tab);
        view.window().dispatch_event(WindowEvent::KeyReleased { text: Key::Shift.into() });
        render(view);
        let (_, y, _, height) = rect(&remove_item);
        assert!(remove_item.is_visible() && y >= 8. && y + height <= close_rect.1,
            "reverse Tab reveals the last menu action: {y} + {height}");
        assert_eq!(rect(&close), close_rect);
        key(view, Key::Tab);
        key(view, Key::Tab);
        render(view);
        let (_, y, _, height) = rect(&accessible_matching(view, "Add Playlist", true));
        assert!(y >= 8. && y + height <= 180. - 8., "Tab wraps back to the first action");
    });
}

#[test]
fn window_popups_render_one_backdrop_in_light_and_dark() {
    fn corner(view: &MainWindow) -> [u8; 3] {
        render(view);
        let shot = view.window().take_snapshot().unwrap();
        let offset = 4 * (2 * shot.width() as usize + 2);
        shot.as_bytes()[offset..offset + 3].try_into().unwrap()
    }

    fn assert_dimmed(view: &MainWindow, background: [u8; 3], theme: &str, popup: &str) {
        let expected = background.map(|channel| ((u16::from(channel) * 7 + 7) / 15) as u8);
        let actual = corner(view);
        assert!(
            actual.iter().zip(expected).all(|(actual, expected)| actual.abs_diff(expected) <= 1),
            "{theme} {popup} backdrop: {actual:?}, expected {expected:?} for {background:?}"
        );
    }

    notice_window(|view| {
        for (theme, name) in [(1, "Light"), (2, "Dark")] {
            view.set_color_theme_index(theme);
            view.set_section(2);
            view.invoke_choose_settings_category(0);
            let background = corner(view);

            view.set_source_confirm_open(true);
            assert_dimmed(view, background, name, "source removal");
            view.set_source_confirm_open(false);

            view.set_field_revision("fields-1".into());
            view.invoke_open_field_reset();
            assert_dimmed(view, background, name, "field reset");
            key(view, slint::platform::Key::Escape);

            view.set_field_popup(true);
            assert_dimmed(view, background, name, "field editor");
            view.set_field_popup(false);

            view.set_metadata_dialog_open(true);
            assert_dimmed(view, background, name, "metadata priority");
            view.set_metadata_dialog_open(false);

            view.set_license_open(true);
            assert_dimmed(view, background, name, "license");
            view.set_license_open(false);

            view.invoke_show_information_popup();
            assert_dimmed(view, background, name, "Details");
            view.invoke_dismiss_information_popup();

            view.set_eq_visible(true);
            view.set_eq_available(true);
            assert_dimmed(view, background, name, "EQ");
            view.set_eq_dialog(3);
            assert_dimmed(view, background, name, "EQ profile above EQ");
            view.set_collection_recovery_notice("Synthetic recovery notice".into());
            assert_dimmed(view, background, name, "recovery above EQ profile");
            view.set_collection_recovery_notice("".into());
            assert_dimmed(view, background, name, "EQ profile after recovery closes");
            view.set_eq_dialog(0);
            assert_dimmed(view, background, name, "EQ after profile closes");
            view.set_eq_visible(false);

            view.set_section(0);
            let background = corner(view);

            view.invoke_open_song_menu("capture".into(), false, 20., 20.);
            assert_dimmed(view, background, name, "song action menu");
            view.invoke_dismiss_song_menu();

            view.set_queue_available(true);
            view.invoke_open_queue_popup(false);
            assert_eq!(corner(view), background, "{name} anchored queue");
            view.invoke_retire_queue_popup();
            view.invoke_open_queue_popup(true);
            assert_dimmed(view, background, name, "queue destination");
            view.invoke_retire_queue_popup();

            view.set_playlist_dialog_revision("playlists-1".into());
            view.invoke_open_playlist_dialog(PlaylistDialogKind::Create, "".into(), "".into(), "".into());
            assert_dimmed(view, background, name, "playlist dialog");
            view.invoke_dismiss_playlist_dialog();

            view.set_picker_session("picker-1".into());
            view.set_destination_picker_open(true);
            assert_dimmed(view, background, name, "destination picker");
            view.set_destination_picker_open(false);
            assert_eq!(corner(view), background, "{name} background after closing");
        }
    });
}

#[test]
fn settings_reset_popup_outside_click_cancels_and_actions_share_a_row() {
    notice_window(|view| {
        view.invoke_choose_settings_category(0);
        view.set_field_revision("fields-1".into());
        let resets = Rc::new(Cell::new(0));
        let sink = resets.clone();
        view.on_field_reset(move |_| sink.set(sink.get()+1));
        for font in [14.,40.] {
            view.set_song_font_size(font);
            let height = if font == 40. {441.} else {700.};
            view.window().set_size(slint::LogicalSize::new(624.,height));
            view.invoke_open_field_reset();
            render(view);
            snapshot(view,&format!("reset-fields-popup-{font}.png"));
            let cancel = rect(&accessible(view,"Cancel"));
            let reset = rect(&accessible_matching(view,"Reset all fields",true));
            assert_eq!(cancel.1,reset.1,"Cancel and Reset stay horizontal");
            assert!(cancel.0 + cancel.2 <= reset.0);
            assert!(cancel.1 >= 0. && cancel.1 + cancel.3 <= height,"focused footer stays visible");
            click(view,2.,2.);
            assert!(!view.get_table_modal_blocked(),"outside click dismisses the confirmation");
            assert_eq!(resets.get(),0,"outside dismissal must not reset fields");
            view.invoke_open_field_reset();
            render(view);
            key(view,slint::platform::Key::Escape);
            render(view);
            assert!(!view.get_table_modal_blocked(),"Escape dismisses the confirmation");
        }
    });
}

#[test]
fn settings_review_source_admission_rejection_allows_cancel_and_remove_retry() {
    use slint::private_unstable_api::re_exports::{AccessibilityAction as Action, AccessibleStringProperty as Property};
    notice_window(|view| {
        view.invoke_choose_settings_category(0);
        view.set_source_confirm_token("confirmation-1".into());
        view.set_source_confirm_path("D:\\Generated\\source".into());
        let cancelled = Rc::new(Cell::new(0));
        let sink = cancelled.clone();
        let weak = view.as_weak();
        view.on_source_cancel(move |token| {
            sink.set(sink.get()+1);
            let view = weak.unwrap();
            view.invoke_source_removal_admission(token,sink.get()>1);
            if sink.get()>1 { view.set_source_confirm_open(false); }
        });
        view.set_source_confirm_open(true);
        render(view);
        let cancel = accessible(view,"Cancel");
        cancel.accessible_action(&Action::Default);
        render(view);
        assert!(view.get_source_confirm_open());
        assert_eq!(cancel.accessible_string_property(Property::Enabled).as_deref(),Some("true"));
        cancel.accessible_action(&Action::Default);
        render(view);
        assert_eq!(cancelled.get(),2);
        assert!(!view.get_source_confirm_open());

        let confirmed = Rc::new(Cell::new(0));
        let sink = confirmed.clone();
        let weak = view.as_weak();
        view.on_source_confirm(move |token| {
            sink.set(sink.get()+1);
            let view = weak.unwrap();
            view.invoke_source_removal_admission(token,sink.get()>1);
            if sink.get()>1 { view.set_source_pending(true); }
        });
        view.set_source_confirm_token("confirmation-2".into());
        view.set_source_confirm_open(true);
        render(view);
        let remove = accessible(view,"Remove source");
        remove.accessible_action(&Action::Default);
        render(view);
        assert_eq!(remove.accessible_string_property(Property::Enabled).as_deref(),Some("true"));
        remove.accessible_action(&Action::Default);
        render(view);
        assert_eq!(confirmed.get(),2);
        assert_eq!(remove.accessible_string_property(Property::Enabled).as_deref(),Some("false"));
        // A delayed rejection for another confirmation cannot unlock this one.
        view.invoke_source_removal_admission("confirmation-1".into(),false);
        remove.accessible_action(&Action::Default);
        assert_eq!(confirmed.get(),2);
        view.set_source_confirm_open(false);
        view.set_source_pending(false);
    });
}

#[test]
fn settings_review_source_focus_waits_for_completion_catalog_and_rows_then_uses_add_fallback() {
    notice_window(|view| {
        view.invoke_choose_settings_category(0);
        let row = |id:&str| SourceRow {id:id.into(),request:"request-1".into(),path:format!("D:\\Generated\\{id}").into(),name:id.into(),kind:"Folder".into(),details:"Ready".into()};
        view.set_source_total(2);
        view.set_source_catalog("catalog-1".into());
        view.set_source_rows_catalog("catalog-1".into());
        view.set_source_rows(slint::ModelRc::new(slint::VecModel::from(vec![row("first"),row("second")])));
        render(view);
        view.invoke_focus_settings_field(3);
        render(view);
        key(view,slint::platform::Key::Tab);
        render(view);
        assert_eq!(view.get_settings_source_focused_field(),1);
        view.set_source_confirm_token("confirmation-1".into());
        view.set_source_confirm_open(true);
        render(view);
        view.set_source_pending(true);
        view.set_source_confirm_open(false);
        render(view);
        view.set_source_rows(slint::ModelRc::default());
        view.set_source_catalog("catalog-2".into());
        view.set_source_total(1);
        render(view);
        assert_eq!(view.get_settings_source_focused_field(),-1);
        view.set_source_pending(false);
        render(view);
        assert_eq!(view.get_settings_source_focused_field(),-1,"no focus on a stale/unloaded page");
        view.set_source_rows(slint::ModelRc::new(slint::VecModel::from(vec![row("first")])));
        view.set_source_rows_catalog("catalog-2".into());
        render(view);
        assert_eq!(view.get_settings_source_focused_field(),0,"clamped return survives pending and catalog replacement");

        view.set_source_confirm_token("confirmation-2".into());
        view.set_source_confirm_open(true);
        render(view);
        view.set_source_pending(true);
        view.set_source_rows(slint::ModelRc::default());
        view.set_source_total(0);
        view.set_source_catalog("catalog-3".into());
        view.set_source_confirm_open(false);
        render(view);
        assert_ne!(view.get_settings_focused_field(),1,"wait for the original pending removal");
        view.set_source_pending(false);
        render(view);
        assert_eq!(view.get_settings_focused_field(),1,"empty list returns focus to Add folder");
    });
}

#[test]
fn settings_review_field_confirmations_block_cached_background_actions_and_category_selection() {
    use slint::private_unstable_api::re_exports::{AccessibilityAction as Action, AccessibleStringProperty as Property, WindowInner};
    notice_window(|view| {
        view.set_queue_available(true);view.set_can_play(true);view.set_transport_stoppable(true);
        view.invoke_choose_settings_category(2);render(view);
        let number = accessible(view,"Large text (titles)");
        let initial_value = number.accessible_string_property(Property::Value);
        let initial_font = view.get_large_font_size();
        view.invoke_choose_settings_category(4);render(view);
        let check = accessible(view,"Keep Kouphonic running in the tray when closing the window");
        let initial_close = view.get_close_to_tray();
        view.invoke_choose_settings_category(0);
        view.set_field_revision("fields-1".into());
        view.set_field_settings_rows(slint::ModelRc::new(slint::VecModel::from(vec![
            FieldSettingsRow {token:"1".into(),name:"Title".into(),icon_index:0,songs:true,sidebar:false,locked:true},
            FieldSettingsRow {token:"2".into(),name:"Artist".into(),icon_index:0,songs:true,sidebar:true,locked:false},
        ])));
        render(view);
        let delete = accessible(view,"Delete Artist");
        let controls = ["Expand navigation","Show songs","Show playlists","Exit","Playback settings","Add files","Add folder","Pause","Next"]
            .map(|label| (label,accessible(view,label)));
        let calls = Rc::new(RefCell::new(Vec::<&'static str>::new()));
        macro_rules! record {($method:ident,$name:literal,$($arg:ident),*)=>{{let sink=calls.clone();view.$method(move |$($arg),*| {$(let _=$arg;)*sink.borrow_mut().push($name);});}};}
        record!(on_collection_navigation,"navigate",section);record!(on_exit,"exit",);
        record!(on_pick_file,"file",);record!(on_pick_folder,"folder",);
        record!(on_play_pause,"play/pause",);record!(on_next,"next",);
        record!(on_field_delete,"delete",token,revision);record!(on_field_reset,"reset",revision);
        for deleting in [false,true] {
            if deleting {delete.accessible_action(&Action::Default);}else{view.invoke_open_field_reset();}
            render(view);
            assert!(view.get_table_modal_blocked(),"confirmation stays available without a binding cycle");
            let focus = WindowInner::from_pub(view.window()).focus_item.borrow().upgrade().unwrap();
            calls.borrow_mut().clear();
            for (label,item) in &controls {
                assert_eq!(item.accessible_string_property(Property::Enabled).as_deref(),Some("false"),"{label}");
                item.accessible_action(&Action::Default);
            }
            delete.accessible_action(&Action::Default);
            check.accessible_action(&Action::Default);
            number.accessible_action(&Action::SetValue("40".into()));
            number.accessible_action(&Action::Increment);
            view.invoke_choose_settings_category(2);
            render(view);
            assert!(calls.borrow().is_empty(),"background emitted intents: {:?}",calls.borrow());
            assert_eq!(view.get_section(),2);assert_eq!(view.get_settings_category(),0);
            assert_eq!(view.get_large_font_size(),initial_font);assert_eq!(view.get_close_to_tray(),initial_close);
            assert_eq!(number.accessible_string_property(Property::Value),initial_value);
            assert_eq!(WindowInner::from_pub(view.window()).focus_item.borrow().upgrade().unwrap(),focus);
            let confirm = accessible_matching(view,if deleting {"Delete field"}else{"Reset all fields"},true);
            let (cancel_x, cancel_y, cancel_width, _) = rect(&accessible_matching(view, "Cancel", true));
            let (confirm_x, confirm_y, confirm_width, _) = rect(&confirm);
            assert!((confirm_y - cancel_y).abs() < 0.5);
            assert!(confirm_width > 0. && cancel_width > 0.);
            assert!((confirm_x - cancel_x - cancel_width - 8.).abs() < 0.5);
            confirm.accessible_action(&Action::Default);
            render(view);
            assert!(!view.get_table_modal_blocked());
            assert_eq!(&*calls.borrow(),&[if deleting {"delete"}else{"reset"}],"actual modal action remains usable");
        }
    });
}

#[test]
fn license_reading_width_fixed_footer_and_outside_click_preserve_modal_ownership() {
    notice_window(|view| {
        view.invoke_focus_settings_field(0);
        render(view);
        view.invoke_oss_requested(0);
        // A long unbroken source line should get more reading space.
        view.set_license_text("Long source prose with Unicode 雪 and spaces. ".repeat(20).into());
        render(view);
        let wide = view.get_license_text_viewport_rect();
        let exact = "A hard-wrapped license with Unicode 雪.\nShort source lines stay unchanged.\n".repeat(70);
        view.set_license_text(exact.clone().into());
        render(view);
        let narrow = view.get_license_text_viewport_rect();
        assert!(narrow.width < wide.width - 150., "hard-wrapped text should shrink the popup: {wide:?} -> {narrow:?}");
        assert_eq!(view.get_license_text().as_str(), exact);
        let (close_x, close_y, close_w, close_h) = rect(&accessible(view, "Close"));
        let inset = ((narrow.width + 16.) * 0.05).clamp(8., 20.);
        assert!((close_x - (narrow.x - 8.) - inset).abs() < 0.5);
        assert!(close_y > narrow.y + narrow.height);
        assert!((close_y + close_h - view.get_popup_available_bottom() + 16.).abs() < 0.5);
        // The chrome and reading surface keep the modal open.
        click(view, narrow.x + 20., narrow.y - 4.);
        assert!(view.get_license_open());
        click(view, narrow.x + 20., narrow.y + 20.);
        assert!(view.get_license_open());
        snapshot(view, "license-hardwrapped-1280-font14.png");
        click(view, 4., narrow.y + 30.);
        assert!(!view.get_license_open());
        assert_eq!(view.get_settings_focused_field(), 0);
        assert!(view.get_license_text().is_empty());
        // The same row can reopen, retain keyboard trapping and close normally.
        view.invoke_oss_requested(0);
        render(view);
        key(view, slint::platform::Key::Tab);
        key(view, slint::platform::Key::PageDown);
        render(view);
        assert!(view.get_license_text_scroll_y() < 0.);
        key(view, slint::platform::Key::Escape);
        render(view);
        assert_eq!(view.get_settings_focused_field(), 0);
        assert!(close_w > 0.);
        view.set_song_font_size(40.);
        view.set_large_font_size(64);
        view.window().set_size(slint::LogicalSize::new(624., 441.));
        view.invoke_oss_requested(0);
        view.set_license_title("Long component name with a long version identifier 1234567890".into());
        render(view);
        assert!(view.get_license_text_viewport_height() > view.get_song_font_size() * 1.3);
        snapshot(view, "license-long-title-624x441-font40.png");
        key(view, slint::platform::Key::Escape);
    });
}

fn license_index(view: &MainWindow) -> i32 {
    (0..view.get_oss_rows().row_count())
        .find(|&i| {
            view.get_oss_rows()
                .row_data(i)
                .unwrap()
                .name
                .starts_with("i-slint-core ")
        })
        .unwrap() as i32
}

fn active_focus_flags(view: &MainWindow) -> usize {
    use slint::private_unstable_api::re_exports::{FocusScope, ItemRc, WindowInner};
    let mut pending = vec![ItemRc::new_root(
        WindowInner::from_pub(view.window()).component(),
    )];
    let mut count = 0;
    while let Some(item) = pending.pop() {
        if let Some(scope) = item.downcast::<FocusScope>() {
            let scope = scope.as_pin_ref();
            if FocusScope::FIELD_OFFSETS.enabled().apply_pin(scope).get()
                && FocusScope::FIELD_OFFSETS.has_focus().apply_pin(scope).get()
                && item.is_visible()
            {
                count += 1;
            }
        }
        let mut child = item.first_child();
        while let Some(item) = child {
            child = item.next_sibling();
            pending.push(item);
        }
    }
    count
}

fn wheel(view: &MainWindow, x: f32, y: f32, delta: f32) {
    use slint::platform::WindowEvent;
    let position = slint::LogicalPosition::new(x, y);
    view.window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    view.window().dispatch_event(WindowEvent::PointerScrolled {
        position,
        delta_x: 0.,
        delta_y: delta,
    });
    render(view);
}

#[test]
fn license_modal_consumes_backdrop_chrome_and_boundary_wheels_but_scrolls_its_text() {
    notice_window(|view| {
        let index = license_index(view);
        view.invoke_focus_settings_field(index);
        render(view);
        let background = view.get_settings_scroll_y();
        assert!(
            background < -100.,
            "put the background inside its scroll range"
        );
        view.invoke_oss_requested(index);
        render(view);
        let text = view.get_license_text_viewport_rect();
        assert_eq!(view.get_license_text_scroll_y(), 0.);
        // The wide window leaves real Settings content behind both margins and
        // behind the modal's chrome. A pointer blocker alone previously leaked.
        for (label, x, y) in [
            ("left backdrop", 100., text.y + 80.),
            ("right backdrop", 1200., text.y + 80.),
            ("chrome", text.x + 80., text.y - 4.),
        ] {
            for delta in [-160., 160.] {
                wheel(view, x, y, delta);
                assert_eq!(
                    view.get_settings_scroll_y(),
                    background,
                    "{label}, delta={delta}"
                );
                assert_eq!(
                    view.get_license_text_scroll_y(),
                    0.,
                    "chrome/backdrop must not scroll license text"
                );
            }
        }
        let x = text.x + text.width / 2.;
        let y = text.y + text.height / 2.;
        wheel(view, x, y, -160.);
        assert!(
            view.get_license_text_scroll_y() < 0.,
            "the text viewport still accepts wheel input"
        );
        assert_eq!(view.get_settings_scroll_y(), background);
        key(view, slint::platform::Key::Tab); // Close -> read-only text viewport.
        key(view, slint::platform::Key::End);
        render(view);
        let bottom = view.get_license_text_scroll_y();
        assert!(bottom < -100.);
        wheel(view, x, y, -160.);
        assert_eq!(view.get_license_text_scroll_y(), bottom);
        assert_eq!(
            view.get_settings_scroll_y(),
            background,
            "bottom-boundary event must not escape"
        );
        key(view, slint::platform::Key::Home);
        render(view);
        wheel(view, x, y, 160.);
        assert_eq!(view.get_license_text_scroll_y(), 0.);
        assert_eq!(
            view.get_settings_scroll_y(),
            background,
            "top-boundary event must not escape"
        );
        key(view, slint::platform::Key::Escape);
        render(view);
        assert!(!view.get_license_open());
        assert_eq!(view.get_settings_focused_field(), index);
        assert_eq!(view.get_settings_scroll_y(), background);
        eprintln!(
            "LICENSE_WHEEL background={background}, inner-bottom={bottom}, restored-row={index}"
        );
    });
}

#[test]
fn settings_editors_and_details_block_background_wheel_outside_the_surface() {
    notice_window(|view| {
        view.invoke_focus_settings_field(license_index(view));
        render(view);
        assert!(view.get_settings_scroll_y() < -100.);

        view.set_field_popup(true);
        render(view);
        let background = view.get_settings_scroll_y();
        wheel(view, 1240., 400., 120.);
        assert_eq!(view.get_settings_scroll_y(), background, "field editor backdrop");
        view.set_field_popup(false);
        render(view);

        view.set_metadata_dialog_open(true);
        render(view);
        let background = view.get_settings_scroll_y();
        wheel(view, 1240., 400., 120.);
        assert_eq!(view.get_settings_scroll_y(), background, "metadata editor backdrop");
        view.set_metadata_dialog_open(false);
        render(view);

        view.invoke_show_information_popup();
        render(view);
        let background = view.get_settings_scroll_y();
        wheel(view, 1240., 400., 120.);
        assert_eq!(view.get_settings_scroll_y(), background, "details backdrop");
        view.invoke_dismiss_information_popup();
        render(view);
        wheel(view, 1240., 400., 120.);
        assert!(view.get_settings_scroll_y() > background, "same wheel reaches Settings after dismissal");
    });
}

#[test]
fn license_modal_disables_cached_background_accessibility_actions_and_restores_them() {
    use slint::private_unstable_api::re_exports::{
        AccessibilityAction as Action, AccessibleStringProperty as Property,
    };
    notice_window(|view| {
        view.set_queue_available(true);
        view.set_can_play(true);
        view.set_transport_stoppable(true);
        view.set_can_seek(true);
        view.set_duration(120.);
        view.set_position(10.);
        view.set_gain_percent(40.);
        view.set_notification_rows(slint::ModelRc::new(slint::VecModel::from(vec![
            NotificationRow {
                id: "notice-1".into(),
                generation: "generation-1".into(),
                text: "Synthetic pending settings".into(),
                error: false,
                action: "Apply pending settings".into(),
                action_token: "token-1".into(),
                settings: false,
                fixed_height: false,
            },
        ])));
        render(view);
        view.invoke_choose_settings_category(2);
        render(view);
        let number = accessible(view, "Large text (titles)");
        view.invoke_choose_settings_category(4);
        render(view);
        let check = accessible(
            view,
            "Keep Kouphonic running in the tray when closing the window",
        );
        let autoplay = accessible(view, "Autoplay on startup");
        view.invoke_choose_settings_category(5);
        render(view);
        view.set_github_configured(true);
        view.invoke_focus_settings_field(view.get_oss_rows().row_count() as i32 + 1);
        render(view);
        let github = accessible(view, "GitHub repository (opens in your browser)");
        let index = license_index(view);
        view.invoke_focus_settings_field(index);
        render(view);
        let row = view.get_oss_rows().row_data(index as usize).unwrap();
        let origin = accessible(
            view,
            &format!("{}, {}. Open license text", row.name, row.license),
        );
        let labels = [
            "Expand navigation",
            "Show songs",
            "Show playlists",
            "Show settings",
            "Exit",
            "Library settings",
            "Playback settings",
            "Appearance settings",
            "Layout settings",
            "Application settings",
            "About settings",
            "Equalizer and ReplayGain",
            "Repeat: Off",
            "Mute",
            "Previous",
            "Pause",
            "Next",
        ];
        let mut controls = labels
            .iter()
            .map(|label| (*label, accessible(view, label)))
            .collect::<Vec<_>>();
        controls.push(("GitHub repository (opens in your browser)",github));
        let seek = accessible(view, "Seek position in seconds");
        let volume = accessible(view, "Application volume percent");
        let number_value = number.accessible_string_property(Property::Value);
        let volume_value = volume.accessible_string_property(Property::Value);
        let closed_to_tray = view.get_close_to_tray();
        let font = view.get_large_font_size();
        let rail = view.get_rail_choice();
        let calls = Rc::new(RefCell::new(Vec::<&'static str>::new()));
        macro_rules! record {($method:ident,$name:literal,$($arg:ident),*)=>{{let sink=calls.clone();view.$method(move |$($arg),*| {$(let _=$arg;)*sink.borrow_mut().push($name);});}};}
        record!(on_exit, "exit",);
        record!(on_github_requested, "github",);
        record!(on_collection_navigation, "navigate", section);
        record!(on_eq_open, "eq",);
        record!(on_previous, "previous",);
        record!(on_play_pause, "play/pause",);
        record!(on_next, "next",);
        record!(on_repeat_requested, "repeat", mode);
        record!(on_mute_requested, "mute", value);
        record!(on_gain, "gain", value);
        record!(on_seek, "seek", value);
        record!(on_begin_seek, "begin seek",);
        record!(on_end_seek, "end seek",);
        record!(on_notification_action, "notification action", id, token);
        record!(on_notification_dismiss, "notification dismiss", id);
        record!(on_autoplay_requested, "autoplay", value);
        for (label, item) in &controls {
            assert_eq!(
                item.accessible_string_property(Property::Enabled)
                    .as_deref(),
                Some("true"),
                "initially enabled: {label}"
            );
        }
        view.invoke_oss_requested(index);
        render(view);
        let modal_focus =
            slint::private_unstable_api::re_exports::WindowInner::from_pub(view.window())
                .focus_item
                .borrow()
                .upgrade()
                .unwrap();
        calls.borrow_mut().clear();
        let background = view.get_settings_scroll_y();
        for (label, item) in &controls {
            assert_eq!(
                item.accessible_string_property(Property::Enabled)
                    .as_deref(),
                Some("false"),
                "disabled during license: {label}"
            );
            item.accessible_action(&Action::Default);
        }
        for item in [&number, &check, &autoplay, &seek, &volume] {
            assert_eq!(
                item.accessible_string_property(Property::Enabled)
                    .as_deref(),
                Some("false")
            );
        }
        assert_eq!(
            origin
                .accessible_string_property(Property::Enabled)
                .as_deref(),
            Some("false")
        );
        origin.accessible_action(&Action::Default);
        // Deliberately invoke retained handles despite disabled/hidden flags.
        // Fluent Button and SpinBox can dispatch their callbacks in this path.
        check.accessible_action(&Action::Default);
        autoplay.accessible_action(&Action::Default);
        for item in [&seek, &volume, &number] {
            item.accessible_action(&Action::SetValue("80".into()));
            item.accessible_action(&Action::Increment);
            item.accessible_action(&Action::Decrement);
        }
        render(view);
        assert!(
            calls.borrow().is_empty(),
            "blocked actions issued intents: {:?}",
            calls.borrow()
        );
        assert!(view.get_license_open());
        assert!(!view.get_eq_visible());
        assert_eq!(view.get_section(), 2);
        assert_eq!(view.get_settings_category(), 5);
        assert_eq!(view.get_rail_choice(), rail);
        assert_eq!(view.get_close_to_tray(), closed_to_tray);
        assert_eq!(view.get_large_font_size(), font);
        assert_eq!(view.get_position(), 10.);
        assert_eq!(view.get_gain_percent(), 40.);
        assert_eq!(
            number.accessible_string_property(Property::Value),
            number_value
        );
        assert_eq!(
            volume.accessible_string_property(Property::Value),
            volume_value
        );
        assert_eq!(view.get_settings_scroll_y(), background);
        assert_eq!(
            slint::private_unstable_api::re_exports::WindowInner::from_pub(view.window())
                .focus_item
                .borrow()
                .upgrade()
                .unwrap(),
            modal_focus,
            "cached actions kept the actual modal focus item"
        );
        assert_eq!(
            view.get_settings_focused_field(),
            -1,
            "no background row regained focus"
        );
        key(view, slint::platform::Key::Tab);
        key(view, slint::platform::Key::PageDown);
        render(view);
        assert!(
            view.get_license_text_scroll_y() < 0.,
            "cached background actions did not steal modal keyboard focus"
        );
        key(view, slint::platform::Key::Escape);
        render(view);
        assert!(!view.get_license_open());
        assert_eq!(view.get_settings_focused_field(), index);
        view.invoke_oss_requested(index);
        render(view);
        assert_eq!(
            active_focus_flags(view),
            1,
            "reopening after reader focus has one active focus indicator"
        );
        for label in ["Apply pending settings", "Dismiss notification"] {
            let control = accessible_matching(view, label, true);
            control.accessible_action(&Action::Default);
            assert!(view.get_license_open());
        }
        assert_eq!(&*calls.borrow(), &["notification action", "notification dismiss"]);
        calls.borrow_mut().clear();
        accessible(view, "Close").accessible_action(&Action::Default);
        render(view);
        assert_eq!(view.get_settings_focused_field(), index);
        for (label, item) in &controls {
            assert_eq!(
                item.accessible_string_property(Property::Enabled)
                    .as_deref(),
                Some("true"),
                "restored after close: {label}"
            );
        }
        assert_eq!(view.get_settings_scroll_y(), background);
        accessible(view, "Equalizer and ReplayGain").accessible_action(&Action::Default);
        assert_eq!(&*calls.borrow(), &["eq"]);
        eprintln!(
            "LICENSE_AX blocked={} buttons plus cached settings and numeric controls; restored-row={index}",
            controls.len()
        );
    });
}

#[test]
fn shaped_metrics_group_locally_wrap_without_font_shrink_and_ignore_icon_accessible_labels() {
    platform();
    let view = SizingProbe::new().unwrap();
    for font in [10., 14., 40.] {
        view.set_size(font);
        view.window().set_size(slint::LogicalSize::new(624., 900.));
        view.set_label("WWW".into());
        render(&view);
        let wide = view.get_natural();
        view.set_label("iii".into());
        render(&view);
        assert!(wide > view.get_natural());
        for label in [
            "Save audio settings",
            "Waiting for the selected settings operation to complete 音楽",
            "LongUnbrokenFutureLabelABCDEFGHIJKLMNOPQRSTUVWXYZ",
        ] {
            view.set_label(label.into());
            view.window().set_size(slint::LogicalSize::new(220., 900.));
            render(&view);
            assert!(view.get_contained(), "font={font} label={label}");
            assert_eq!(view.get_first_width(), view.get_second_width());
            assert!(view.get_first_width() <= 220.);
        }
    }
    view.set_icon_only(true);
    view.set_label("A very long accessible delete description".into());
    render(&view);
    let natural = view.get_natural();
    view.set_label("Delete".into());
    render(&view);
    assert_eq!(natural, view.get_natural());
}

#[test]
fn finite_popup_transitions_and_selector_keyboard_preserve_selection() {
    let time = platform();
    let view = MotionProbe::new().unwrap();
    render(&view);
    for (speed, duration) in [(0, 260), (1, 182), (2, 117), (3, 0)] {
        view.set_speed(speed);
        view.set_shown(true);
        render(&view);
        if duration > 0 {
            assert!(view.get_progress() < 1.);
            time.set(time.get() + Duration::from_millis(duration / 2));
            render(&view);
            assert!(view.get_progress() > 0. && view.get_progress() < 1.);
        }
        time.set(time.get() + Duration::from_millis(duration + 1));
        render(&view);
        assert_eq!(view.get_progress(), 1.);
        assert!(!view.get_active());
        assert!(!view.window().has_active_animations());
        view.set_shown(false);
        render(&view);
        if duration > 0 {
            assert_eq!(view.get_progress(), 1.);
            assert!(view.get_active());
            time.set(time.get() + Duration::from_millis(duration / 2));
            render(&view);
            assert!(view.get_progress() > 0. && view.get_progress() < 1.);
        }
        time.set(time.get() + Duration::from_millis(duration + 1));
        render(&view);
        assert_eq!(view.get_progress(), 0.);
        assert!(!view.get_active());
        assert!(!view.window().has_active_animations());
    }
    view.set_speed(0);
    view.set_shown(true);
    render(&view);
    time.set(time.get() + Duration::from_millis(60));
    render(&view);
    view.set_allowed(false);
    render(&view);
    assert_eq!(view.get_progress(), 1.);
    view.set_allowed(true);
    render(&view);
    assert_eq!(view.get_progress(), 1.);
    view.set_shown(false);
    render(&view);
    assert!(view.get_active());
    view.set_allowed(false);
    render(&view);
    assert_eq!(view.get_progress(), 0.);
    assert!(!view.get_active());
    view.invoke_focus_choice();
    key(&view, slint::platform::Key::DownArrow);
    assert_eq!(view.get_selected(), 1);
    assert_eq!(view.get_value(), "Second 音楽");
    view.invoke_open_choices();
    render(&view);
    view.invoke_close_choices();
    time.set(time.get() + Duration::from_secs(1));
    render(&view);
    assert!(!view.window().has_active_animations());
}

#[test]
fn popup_transition_reverses_a_reopen_and_counts_only_active_motion() {
    let time = platform();
    let view = MotionProbe::new().unwrap();
    let policy = view.global::<PopupPolicy>();
    render(&view);
    assert_eq!(policy.get_active_count(), 0);

    view.set_shown(true);
    render(&view);
    assert_eq!(policy.get_active_count(), 1);
    time.set(Duration::from_millis(270));
    render(&view);
    assert_eq!(policy.get_active_count(), 0);

    view.invoke_open_choices();
    view.set_shown(false);
    render(&view);
    assert_eq!(policy.get_active_count(), 2);
    view.invoke_close_choices();
    render(&view);
    assert_eq!(policy.get_active_count(), 1, "only the remaining fade is active");

    time.set(Duration::from_millis(340));
    render(&view);
    let closing_progress = view.get_progress();
    assert!(closing_progress > 0. && closing_progress < 1.);
    view.set_shown(true);
    render(&view);
    assert!((view.get_progress() - closing_progress).abs() < 0.001);
    assert_eq!(policy.get_active_count(), 1);
    time.set(Duration::from_millis(640));
    render(&view);
    assert_eq!(view.get_progress(), 1.);
    assert_eq!(policy.get_active_count(), 0);
}

#[test]
fn equalizer_footer_stays_fixed_while_scrolling_and_loses_input_on_close() {
    use slint::platform::{Key, WindowEvent};
    use slint::private_unstable_api::re_exports::{AccessibilityAction as Action, AccessibleStringProperty as Property};
    std::thread::Builder::new()
        .stack_size(4 * 1024 * 1024)
        .spawn(|| {
            let time = platform();
            let view = MainWindow::new().unwrap();
            view.set_ready(true);
            view.set_eq_available(true);
            let weak = view.as_weak();
            view.on_eq_close(move || weak.unwrap().set_eq_visible(false));
            view.window().set_size(slint::LogicalSize::new(624., 441.));
            view.set_song_font_size(40.);
            view.set_eq_visible(true);
            render(&view);
            time.set(Duration::from_millis(275));
            render(&view);
            assert_eq!(view.get_eq_editor_progress(), 1.);
            let close = accessible_matching(&view, "Close equalizer", true);
            let (_, y, _, height) = rect(&close);
            let panel_bottom = view.get_eq_panel_y() + view.get_eq_panel_height();
            assert!((panel_bottom - y - height - 8.).abs() < 0.5);
            assert!((view.get_popup_available_bottom() - panel_bottom - 8.).abs() < 0.5);
            assert!(view.get_eq_content_height() > view.get_eq_viewport_height());
            let plot_y = view.get_eq_plot_y();
            view.window().dispatch_event(WindowEvent::PointerScrolled {
                position: slint::LogicalPosition::new(200., 180.),
                delta_x: 0.,
                delta_y: -300.,
            });
            render(&view);
            assert!(view.get_eq_plot_y() < plot_y);
            assert_eq!(rect(&close).1, y);
            key(&view, Key::Tab);
            close.accessible_action(&Action::Default);
            render(&view);
            assert!(!view.get_eq_visible());
            assert_eq!(close.accessible_string_property(Property::Enabled).as_deref(), Some("false"));
            assert!(close.is_visible());
            time.set(Duration::from_millis(400));
            render(&view);
            assert!(view.get_eq_editor_progress() > 0. && view.get_eq_editor_progress() < 1.);
            time.set(Duration::from_millis(550));
            render(&view);
            assert!(!close.is_visible());
            assert!(!view.get_eq_motion_active());
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn playlist_delete_confirmation_places_cancel_first_and_uses_a_red_action() {
    notice_window(|view| {
        view.set_section(0);
        view.set_color_theme_index(1);
        view.set_playlist_dialog_revision("playlist-revision".into());
        render(view);
        let submits = Rc::new(Cell::new(0));
        let sink = submits.clone();
        view.on_playlist_submitted(move |_, _, _, _, _, _| sink.set(sink.get() + 1));

        let open = || {
            view.invoke_open_playlist_dialog(
                PlaylistDialogKind::Delete,
                "playlist-token".into(),
                "Evening".into(),
                "".into(),
            );
            render(view);
        };
        open();
        let cancel = accessible_matching(view, "Cancel", true);
        let confirm = accessible_matching(view, "Delete playlist", true);
        let (cancel_x, cancel_y, cancel_width, _) = rect(&cancel);
        let (confirm_x, confirm_y, confirm_width, _) = rect(&confirm);
        assert!((cancel_y - confirm_y).abs() < 0.5);
        assert!(cancel_width > 0. && confirm_width > 0.);
        assert!((confirm_x - cancel_x - cancel_width - 8.).abs() < 0.5);
        let shot = view.window().take_snapshot().unwrap();
        let offset = (((confirm_y + 8.) as usize * shot.width() as usize)
            + (confirm_x + 8.) as usize)
            * 4;
        assert_eq!(&shot.as_bytes()[offset..offset + 3], &[168, 33, 46]);
        key(view, slint::platform::Key::Space);
        assert_eq!(submits.get(), 0, "Space activates the focused Cancel button");
        assert!(!view.get_collection_modal());

        open();
        key(view, slint::platform::Key::Return);
        assert_eq!(submits.get(), 1);
    });
}

#[test]
fn about_cached_activation_outside_settings_keeps_reentry_scroll_and_retirement() {
    use slint::private_unstable_api::re_exports::AccessibilityAction;
    notice_window(|view| {
        let about = accessible(view, "About settings");
        let count = view.get_oss_rows().row_count();
        view.invoke_focus_settings_field(count as i32 - 1);
        render(view);
        let offset = view.get_settings_scroll_y();
        assert!(offset < 0.);
        view.invoke_choose_settings_category(4);
        render(view);
        view.set_section(0);
        render(view);
        assert_eq!(view.get_oss_rows().row_count(), 0);
        about.accessible_action(&AccessibilityAction::Default);
        view.invoke_about_requested();
        render(view);
        let offscreen_category = view.get_settings_category();
        let offscreen_rows = view.get_oss_rows().row_count();
        println!("ABOUT_CACHED offscreen-category={offscreen_category}, offscreen-rows={offscreen_rows}");
        view.set_section(2);
        render(view);
        view.invoke_choose_settings_category(5);
        render(view);
        assert!((view.get_settings_scroll_y() - offset).abs() < 1., "same-width cached-action reentry preserves About scroll: expected {offset}, got {}", view.get_settings_scroll_y());
        assert_eq!(offscreen_category, 4, "cached category activation outside Settings must be retired");
        assert_eq!(offscreen_rows, 0, "cached activation must not rematerialize hidden notice rows");
        assert_eq!(view.get_oss_rows().row_count(), count);
    });
}

#[test]
fn about_settings_exit_with_open_license_dismisses_and_reopens_without_stale_focus() {
    notice_window(|view| {
        view.invoke_focus_settings_field(0);
        render(view);
        let retained: Rc<dyn Model<Data = OssRow>> = view.get_oss_rows().try_into().unwrap();
        let retired = Rc::downgrade(&retained);
        drop(retained);
        view.invoke_oss_requested(0);
        render(view);
        assert!(view.get_license_open());
        assert!(!view.get_license_text().is_empty());
        view.set_section(0);
        render(view);
        assert!(!view.get_license_open());
        assert!(view.get_license_text().is_empty());
        assert_eq!(view.get_oss_rows().row_count(), 0);
        assert!(retired.upgrade().is_none());
        view.set_section(2);
        render(view);
        assert_eq!(view.get_settings_focused_category(), 5);
        assert!(view.invoke_settings_tab(false));
        render(view);
        assert_eq!(view.get_settings_focused_field(), view.get_oss_rows().row_count() as i32 + 1);
        assert!(view.invoke_settings_tab(false));
        render(view);
        assert_eq!(view.get_settings_focused_field(), view.get_oss_rows().row_count() as i32);
        assert!(view.invoke_settings_tab(false));
        render(view);
        assert_eq!(view.get_settings_focused_field(), 0);
        view.invoke_oss_requested(0);
        render(view);
        assert!(view.get_license_open());
        view.invoke_dismiss_license();
        render(view);
        assert!(!view.get_license_open());
        assert_eq!(view.get_settings_focused_field(), 0);
        assert_eq!(active_focus_flags(view), 1);
    });
}

#[test]
fn about_projection_retires_on_settings_exit_and_reopens_with_scroll_and_focus() {
    notice_window(|view| {
        let count = view.get_oss_rows().row_count();
        assert!(count > 200);
        view.invoke_focus_settings_field(count as i32 - 1);
        render(view);
        let offset = view.get_settings_scroll_y();
        assert!(offset < 0.);
        let retained: Rc<dyn Model<Data = OssRow>> = view.get_oss_rows().try_into().unwrap();
        let retired = Rc::downgrade(&retained);
        drop(retained);
        view.set_section(0);
        render(view);
        assert_eq!(view.get_oss_rows().row_count(), 0);
        assert!(retired.upgrade().is_none(), "original projected model must actually retire");
        assert_eq!(view.get_settings_category(), 5);
        view.set_section(2);
        render(view);
        assert_eq!(view.get_oss_rows().row_count(), count);
        assert!((view.get_settings_scroll_y() - offset).abs() < 1., "About scroll survives model reconstruction: expected {offset}, got {}", view.get_settings_scroll_y());
        assert_eq!(view.get_settings_focused_category(), 5);
        assert!(view.invoke_settings_tab(false));
        render(view);
        assert_eq!(view.get_settings_focused_field(), view.get_oss_rows().row_count() as i32 + 1);
        assert!(view.invoke_settings_tab(false));
        render(view);
        assert_eq!(view.get_settings_focused_field(), view.get_oss_rows().row_count() as i32);
        assert!(view.invoke_settings_tab(false));
        render(view);
        assert_eq!(view.get_settings_focused_field(), 0);
        view.invoke_oss_requested(0);
        render(view);
        assert!(view.get_license_open());
        assert!(view.get_license_text().contains("Permission is hereby granted"));
        view.invoke_dismiss_license();
        render(view);
        assert_eq!(view.get_settings_focused_field(), 0);
        // Reopening another category must also restore the retired About page
        // when the user later returns to it.
        view.invoke_focus_settings_field(count as i32 - 1);
        render(view);
        let offset = view.get_settings_scroll_y();
        view.invoke_choose_settings_category(4);
        view.set_section(0);
        render(view);
        assert_eq!(view.get_oss_rows().row_count(), 0);
        view.set_section(2);
        render(view);
        assert_eq!(view.get_oss_rows().row_count(), 0);
        view.invoke_choose_settings_category(5);
        render(view);
        assert_eq!(view.get_oss_rows().row_count(), count);
        assert!((view.get_settings_scroll_y() - offset).abs() < 1.);
        println!("ABOUT_RETIREMENT rows={count}, original-model-released=true, offset={offset}");
    });
}

#[test]
fn github_external_button_keyboard_icon_scope_guards_and_handoff_feedback() {
    use slint::private_unstable_api::re_exports::{AccessibilityAction as Action, AccessibleStringProperty as Property, ComplexText};
    notice_window(|view| {
        let calls = Rc::new(Cell::new(0));
        let failing = Rc::new(Cell::new(false));
        let count = calls.clone(); let fail = failing.clone();
        notices::attach_repository_action(view, move |_| {
            count.set(count.get() + 1);
            if fail.get() { Err("Synthetic browser handoff failure".into()) } else { Ok(()) }
        });
        let index = view.get_oss_rows().row_count() as i32 + 1;
        let button = accessible(view, "GitHub repository (opens in your browser)");
        for font in [14., 40.] {
            view.set_song_font_size(font);
            view.window().set_size(slint::LogicalSize::new(624., if font == 14. {700.} else {441.}));
            view.invoke_focus_settings_category_index(5);
            render(view);
            assert!(view.invoke_settings_tab(false));
            render(view);
            assert_eq!(view.get_settings_focused_field(), index);
            assert!(view.get_github_available());
            let (x,y,w,h) = rect(&button);
            assert!(w > 0. && x >= 0. && x+w <= 624.);
            assert!(y >= view.get_settings_visible_top() - 1.);
            assert!(y+h <= view.get_settings_visible_top()+view.get_settings_visible_height()+1.);
            let mut pending = vec![button.clone()]; let mut glyphs = 0;
            while let Some(item) = pending.pop() {
                if item.is_visible() {
                    if let Some(text) = item.downcast::<ComplexText>() {
                        let text = text.as_pin_ref();
                        if ComplexText::FIELD_OFFSETS.text().apply_pin(text).get() == "\u{e8a7}" {
                            assert_eq!(ComplexText::FIELD_OFFSETS.font_family().apply_pin(text).get(), "Segoe MDL2 Assets");
                            assert!(!item.is_accessible(), "decorative FontIcon is not a second action");
                            let (gx,gy,gw,gh) = rect(&item);
                            assert!(gw > 0. && gh > 0. && gx >= x && gy >= y && gx+gw <= x+w+1. && gy+gh <= y+h+1.);
                            glyphs += 1;
                        }
                    }
                }
                let mut child = item.first_child();
                while let Some(item) = child { child=item.next_sibling(); pending.push(item); }
            }
            assert_eq!(glyphs,1,"one visible OpenInNewWindow FontIcon");
            snapshot(view,&format!("github-font{font}.png"));
            let before = calls.get();
            key(view,slint::platform::Key::Return);
            key(view,slint::platform::Key::Space);
            button.accessible_action(&Action::Default);
            assert_eq!(calls.get(),before+3);
            assert!(view.get_github_error().is_empty());
            assert!(view.invoke_settings_tab(false)); render(view);
            assert_eq!(view.get_settings_focused_field(),index-1);
            assert!(view.invoke_settings_tab(false)); render(view);
            assert_eq!(view.get_settings_focused_field(),0);
            assert!(view.invoke_settings_tab(true)); render(view);
            assert_eq!(view.get_settings_focused_field(),index-1);
            assert!(view.invoke_settings_tab(true)); render(view);
            assert_eq!(view.get_settings_focused_field(),index);
            assert!(view.invoke_settings_tab(true)); render(view);
            assert_eq!(view.get_settings_focused_category(),5);
        }
        let before = calls.get();
        view.invoke_application_license_requested(); render(view);
        assert_eq!(button.accessible_string_property(Property::Enabled).as_deref(),Some("false"));
        button.accessible_action(&Action::Default); view.invoke_github_requested();
        assert_eq!(calls.get(),before);
        key(view,slint::platform::Key::Escape); render(view);
        view.invoke_choose_settings_category(4); render(view);
        button.accessible_action(&Action::Default); view.invoke_github_requested();
        view.set_section(0); view.invoke_github_requested();
        assert_eq!(calls.get(),before);
        view.set_section(2); view.invoke_choose_settings_category(5); view.set_ready(false);
        view.invoke_github_requested(); assert_eq!(calls.get(),before);
        view.set_ready(true); view.set_closing(true); view.invoke_github_requested(); assert_eq!(calls.get(),before);
        view.set_closing(false); view.invoke_focus_settings_field(index); render(view);
        failing.set(true);
        let (x,y,w,h) = rect(&button); click(view,x+w/2.,y+h/2.);
        assert_eq!(calls.get(),before+1);
        assert_eq!(view.get_github_error(),"Synthetic browser handoff failure");
        failing.set(false); button.accessible_action(&Action::Default);
        assert_eq!(calls.get(),before+2);
        assert!(view.get_github_error().is_empty());
    });
}

#[test]
fn application_license_exact_text_keyboard_return_and_cached_action_guards() {
    use slint::private_unstable_api::re_exports::{AccessibilityAction as Action, AccessibleStringProperty as Property};
    notice_window(|view| {
        view.set_github_configured(false);
        assert!(!view.get_github_available());
        let index = view.get_oss_rows().row_count() as i32;
        view.invoke_focus_settings_category_index(5);
        render(view);
        assert!(view.invoke_settings_tab(false));
        render(view);
        assert_eq!(view.get_settings_focused_field(), index);
        let button = accessible(view, "Kouphonic license (GPL-3.0-only)");
        for (width, height, font) in [(624., 700., 14.), (624., 441., 40.)] {
            view.window().set_size(slint::LogicalSize::new(width, height));
            view.set_song_font_size(font);
            render(view);
            snapshot(view, &format!("about-application-license-{font}.png"));
            button.accessible_action(&Action::Default);
            render(view);
            assert!(view.get_license_open());
            assert_eq!(view.get_license_title(), "Kouphonic — GPL-3.0-only");
            assert_eq!(view.get_license_text(), include_str!("../../LICENSE"));
            assert!(view.get_license_text_viewport_height() > font * 1.3);
            snapshot(view, &format!("application-license-{font}.png"));
            assert_eq!(button.accessible_string_property(Property::Enabled).as_deref(), Some("false"));
            // Cached activation cannot retarget an open reader.
            button.accessible_action(&Action::Default);
            view.invoke_oss_requested(0);
            assert_eq!(view.get_license_text(), include_str!("../../LICENSE"));
            key(view, slint::platform::Key::Tab);
            key(view, slint::platform::Key::PageDown);
            render(view);
            assert!(view.get_license_text_scroll_y() < 0.);
            key(view, slint::platform::Key::Escape);
            render(view);
            assert!(!view.get_license_open());
            assert!(view.get_license_text().is_empty());
            eprintln!("APP_LICENSE_RETURN width={width} font={font} app={} enabled={:?} focus={} category={} flags={} button={:?}",
                view.get_license_application(), button.accessible_string_property(Property::Enabled),
                view.get_settings_focused_field(), view.get_settings_focused_category(), active_focus_flags(view), rect(&button));
            assert_eq!(view.get_settings_focused_field(), index);
            assert_eq!(active_focus_flags(view), 1);
        }
        assert!(view.invoke_settings_tab(false));
        render(view);
        assert_eq!(view.get_settings_focused_field(), 0);
        assert!(view.invoke_settings_tab(true));
        render(view);
        assert_eq!(view.get_settings_focused_field(), index);
        assert!(view.invoke_settings_tab(true));
        render(view);
        assert_eq!(view.get_settings_focused_category(), 5);
        // A third-party popup still returns to its own row after the app license.
        view.invoke_focus_settings_field(0);
        view.invoke_oss_requested(0);
        render(view);
        assert!(!view.get_license_application());
        accessible(view, "Close").accessible_action(&Action::Default);
        render(view);
        assert_eq!(view.get_settings_focused_field(), 0);
        view.invoke_choose_settings_category(4);
        button.accessible_action(&Action::Default);
        view.invoke_application_license_requested();
        assert!(!view.get_license_open());
        view.set_section(0);
        view.invoke_application_license_requested();
        assert!(!view.get_license_open());
    });
}

#[test]
fn about_rows_open_exact_text_and_restore_modal_focus_in_one_page_scroll() {
    platform();
    // Use the production construction budget, not an enlarged test-thread stack.
    std::thread::Builder::new()
        .stack_size(4 * 1024 * 1024)
        .spawn(|| {
            platform();
            let view = MainWindow::new().unwrap();
            notices::attach(&view);
            view.set_github_configured(true);
            recovery_focus::attach(&view);
            let _motion = popup_motion::PopupMotion::attach(&view);
            view.set_ready(true);
            view.set_motion_speed_index(3);
            view.set_section(2);
            view.invoke_choose_settings_category(5);
            view.window().set_size(slint::LogicalSize::new(624., 700.));
            render(&view);
            assert!(view.get_oss_rows().row_count() > 200);
            view.invoke_focus_settings_category_index(5);
            render(&view);
            assert!(view.invoke_settings_tab(false));
            render(&view);
            assert_eq!(view.get_settings_focused_field(), view.get_oss_rows().row_count() as i32 + 1);
            assert!(view.invoke_settings_tab(false));
            render(&view);
            assert_eq!(view.get_settings_focused_field(), view.get_oss_rows().row_count() as i32);
            assert!(view.invoke_settings_tab(false));
            render(&view);
            assert_eq!(view.get_settings_focused_field(), 0);
            let first = view.get_oss_rows().row_data(0).unwrap();
            assert!(first.name.contains("accesskit"));
            snapshot(&view, "about-624x700-font14.png");
            view.invoke_oss_requested(0);
            render(&view);
            assert!(view.get_license_open());
            assert!(
                view.get_license_text()
                    .contains("Permission is hereby granted")
            );
            assert!(view.get_license_title().contains("accesskit"));
            snapshot(&view, "license-624x700-font14.png");
            key(&view, slint::platform::Key::Tab);
            key(&view, slint::platform::Key::PageDown);
            render(&view);
            key(&view, slint::platform::Key::Escape);
            render(&view);
            assert!(!view.get_license_open());
            assert!(view.get_license_text().is_empty());
            assert_eq!(view.get_settings_focused_field(), 0);
            view.invoke_focus_settings_field((view.get_oss_rows().row_count() - 1) as i32);
            render(&view);
            assert!(view.get_settings_scroll_y() < 0.);
            let offset = view.get_settings_scroll_y();
            view.invoke_choose_settings_category(4);
            view.invoke_choose_settings_category(5);
            render(&view);
            assert!((view.get_settings_scroll_y() - offset).abs() < 1.);
            for (name, witness) in [
                ("SQLite ", "disclaims copyright"),
                ("Opus ", "patent licenses"),
                ("i-slint-core ", "Selected option: GPL-3.0-only"),
                ("unicode-normalization ", "Unicode-3.0"),
            ] {
                let index = (0..view.get_oss_rows().row_count())
                    .find(|&index| {
                        view.get_oss_rows()
                            .row_data(index)
                            .unwrap()
                            .name
                            .starts_with(name)
                    })
                    .unwrap();
                view.invoke_focus_settings_field(index as i32);
                render(&view);
                view.invoke_oss_requested(index as i32);
                render(&view);
                assert!(view.get_license_text().contains(witness), "{name}");
                view.invoke_dismiss_license();
                render(&view);
            }
            view.set_song_font_size(40.);
            view.set_large_font_size(64);
            view.window().set_size(slint::LogicalSize::new(624., 441.));
            view.invoke_focus_settings_field(0);
            render(&view);
            snapshot(&view, "about-624x441-font40.png");
            view.invoke_oss_requested(0);
            render(&view);
            assert!(view.get_license_text_viewport_height() > view.get_song_font_size() * 1.3);
            snapshot(&view, "license-624x441-font40.png");
            view.invoke_dismiss_license();
            render(&view);
            view.invoke_oss_requested(-1);
            view.invoke_oss_requested(10000);
            assert!(!view.get_license_open());
            view.hide().unwrap();
            drop(view);
        })
        .unwrap()
        .join()
        .unwrap();
}

#[path = "recovery_notice.rs"]
mod recovery_notice;
