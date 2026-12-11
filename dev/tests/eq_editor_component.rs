// GPL-3.0-only. Standalone rustc harness for exact imported Slint components.
// Uses an already built pinned Slint rlib, without the concurrently edited app lib.
slint::slint! {
    export { EqPointRow, EqScalarView } from "../../src/eq_panel.slint";
    import { EqPanel, EqPointRow, EqScalarView, EqPointCheckBox } from "../../src/eq_panel.slint";
    import { EqNumber, EqScalar } from "../../src/eq_controls.slint";
    import { LineEdit } from "std-widgets.slint";
    export component EqScalarHarness inherits Window {
        width: 640px; height: 300px;
        in-out property <float> regular-size: 14;
        in-out property <string> value;
        default-font-size: root.regular-size * 1px;
        out property <float> field-width: scalar.number-width / 1px;
        out property <float> format-width: probe.preferred-width / 1px + 24;
        probe := Text { visible: false; text: "20000.00"; }
        scalar := EqScalar { x: 16px; y: 16px; width: parent.width - 32px; label: "Frequency (Hz)"; value: root.value; enabled: true; }
    }
    export component EqNumberHarness inherits Window {
        in-out property <bool> invalid;
        in-out property <float> font-size: 14;
        default-font-size: root.font-size * 1px;
        width: 300px; height: 400px;
        out property <float> number-height: number.height / 1px;
        out property <string> error: number.validation;
        out property <string> field-name: number.field-accessible-label;
        number := EqNumber { x: 8px; y: 8px; width: parent.width - 16px; value: "NaN"; label: "Point 32 frequency in Hz"; range-label: "20 to 20000 Hz"; invalid: root.invalid; }
    }
    export component EqClearButtonHarness inherits Window {
        width: 300px; height: 120px;
        out property <string> number-text: number.displayed-text;
        out property <string> plain-text: plain.text;
        out property <bool> number-focused: number.has-input-focus;
        out property <bool> plain-focused: plain.has-focus;
        callback edit(string);
        number := EqNumber {
            x: 8px; y: 8px; width: 284px; value: "1000";
            begin => { "test-token" }
            edit(token, text) => { root.edit(text); }
        }
        plain := LineEdit { x: 8px; y: 60px; width: 284px; height: 36px; text: "Plain text"; }
    }
    export component EqHarness inherits Window {
        in property <[EqPointRow]> points;
        in property <[EqScalarView]> scalars;
        in property <string> gain-status;
        callback select-point(string, bool);
        out property <int> point-count: panel.point-count;
        out property <float> content-height: panel.content-height / 1px;
        out property <float> viewport-height: panel.viewport-height / 1px;
        out property <float> content-width: panel.content-width / 1px;
        in-out property <float> font-size: 14;
        default-font-size: root.font-size * 1px;
        in-out property <float> test-width: 760;
        in-out property <float> test-height: 600;
        width: root.test-width * 1px; height: root.test-height * 1px;
        public function reveal(y: length, extent: length) { panel.reveal-area(y, extent); }
        panel := EqPanel {
            width: parent.width; height: parent.height;
            available: true; points: root.points; scalars: root.scalars;
            gain-status: root.gain-status;
            select-point(id, draft) => { root.select-point(id, draft); }
        }
    }
    export component EqSelectionHarness inherits Window {
        width: 260px; height: 240px;
        in-out property <int> selected;
        in-out property <bool> allow-selection: true;
        out property <bool> a-checked: a.checked;
        out property <bool> b-checked: b.checked;
        out property <bool> c-checked: c.checked;
        a := EqPointCheckBox { x: 8px; y: 8px; width: 40px; height: 40px; selected: root.selected == 1; selection-requested => { if root.allow-selection { root.selected = root.selected == 1 ? 0 : 1; } } }
        b := EqPointCheckBox { x: 8px; y: 58px; width: 40px; height: 40px; selected: root.selected == 2; selection-requested => { if root.allow-selection { root.selected = root.selected == 2 ? 0 : 2; } } }
        c := EqPointCheckBox { x: 8px; y: 108px; width: 40px; height: 40px; selected: root.selected == 3; selection-requested => { if root.allow-selection { root.selected = root.selected == 3 ? 0 : 3; } } }
        TouchArea { x: 80px; y: 150px; width: 100px; height: 40px; clicked => { root.selected = 3; } }
    }
}

#[test]
fn eq_component_numeric_input_has_no_clear_button_when_focused() {
    use slint::ComponentHandle;
    use slint::platform::{
        PointerEventButton, WindowEvent,
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
    };
    use std::rc::Rc;
    struct TestPlatform(Rc<MinimalSoftwareWindow>);
    impl slint::platform::Platform for TestPlatform {
        fn create_window_adapter(
            &self,
        ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
            Ok(self.0.clone())
        }
    }
    slint::platform::set_platform(Box::new(TestPlatform(MinimalSoftwareWindow::new(
        RepaintBufferType::ReusedBuffer,
    ))))
    .unwrap();
    let view = EqClearButtonHarness::new().unwrap();
    view.on_edit(|text| panic!("pointer unexpectedly edited the number: {text:?}"));
    view.window().set_size(slint::PhysicalSize::new(300, 120));
    view.show().unwrap();
    view.window().dispatch_event(WindowEvent::WindowActiveChanged(true));
    let click = |x, y| {
        let position = slint::LogicalPosition::new(x, y);
        view.window().dispatch_event(WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Left,
        });
        view.window().dispatch_event(WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Left,
        });
        view.window().take_snapshot().unwrap();
    };
    click(32., 26.);
    assert!(view.get_number_focused());
    click(272., 26.);
    assert_eq!(view.get_number_text(), "1000");

    click(32., 78.);
    assert!(view.get_plain_focused());
    click(272., 78.);
    assert_eq!(view.get_plain_text(), "");
}

#[test]
fn eq_component_scalar_width_is_fixed_per_font_and_fits_bounded_two_decimal_values() {
    use slint::ComponentHandle;
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
    use std::rc::Rc;
    struct TestPlatform(Rc<MinimalSoftwareWindow>);
    impl slint::platform::Platform for TestPlatform {
        fn create_window_adapter(
            &self,
        ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
            Ok(self.0.clone())
        }
    }
    slint::platform::set_platform(Box::new(TestPlatform(MinimalSoftwareWindow::new(
        RepaintBufferType::ReusedBuffer,
    ))))
    .unwrap();
    let view = EqScalarHarness::new().unwrap();
    view.show().unwrap();
    for font in [14., 36.] {
        view.set_regular_size(font);
        let mut expected = None;
        for width in [640, 1280] {
            view.window().set_size(slint::PhysicalSize::new(width, 300));
            for value in ["15000", "19999.99", "20000", "-24", "0.7"] {
                view.set_value(value.into());
                let _ = view.window().take_snapshot().unwrap();
                let field = view.get_field_width();
                assert!(field >= view.get_format_width());
                assert!(field <= width as f32 - 32.);
                if font == 14. {
                    assert_eq!(field, 104.);
                } else {
                    assert!(field > 104.);
                }
                assert_eq!(*expected.get_or_insert(field), field);
            }
        }
    }
    view.hide().unwrap();
}

#[test]
fn eq_component_real_checkbox_writes_rehydrate_every_state_after_a_b_and_graph_selection() {
    use slint::ComponentHandle;
    use slint::platform::{
        PointerEventButton, WindowEvent,
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
    };
    use std::rc::Rc;
    struct TestPlatform(Rc<MinimalSoftwareWindow>);
    impl slint::platform::Platform for TestPlatform {
        fn create_window_adapter(
            &self,
        ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
            Ok(self.0.clone())
        }
    }
    slint::platform::set_platform(Box::new(TestPlatform(MinimalSoftwareWindow::new(
        RepaintBufferType::ReusedBuffer,
    ))))
    .unwrap();
    let view = EqSelectionHarness::new().unwrap();
    view.window().set_size(slint::PhysicalSize::new(260, 240));
    view.show().unwrap();
    let _ = view.window().take_snapshot().unwrap();
    let click = |x, y| {
        let position = slint::LogicalPosition::new(x, y);
        view.window().dispatch_event(WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Left,
        });
        view.window().dispatch_event(WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Left,
        });
    };
    let states = || {
        (
            view.get_a_checked(),
            view.get_b_checked(),
            view.get_c_checked(),
        )
    };
    view.set_allow_selection(false);
    click(16., 20.);
    assert_eq!(states(), (false, false, false));
    view.set_allow_selection(true);
    click(16., 20.);
    assert_eq!(states(), (true, false, false));
    click(16., 70.);
    assert_eq!(states(), (false, true, false));
    click(100., 170.);
    assert_eq!(states(), (false, false, true));
    click(16., 20.);
    assert_eq!(states(), (true, false, false));
    click(16., 20.);
    assert_eq!(states(), (false, false, false));
    view.hide().unwrap();
}

#[test]
fn eq_component_invalid_number_keeps_its_height_and_exposes_the_validation_range() {
    use slint::ComponentHandle;
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
    use std::rc::Rc;
    struct TestPlatform(Rc<MinimalSoftwareWindow>);
    impl slint::platform::Platform for TestPlatform {
        fn create_window_adapter(
            &self,
        ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
            Ok(self.0.clone())
        }
    }
    slint::platform::set_platform(Box::new(TestPlatform(MinimalSoftwareWindow::new(
        RepaintBufferType::ReusedBuffer,
    ))))
    .unwrap();
    let view = EqNumberHarness::new().unwrap();
    for font in [14., 28., 36.] {
        view.set_font_size(font);
        view.set_invalid(false);
        let valid_height = view.get_number_height();
        view.set_invalid(true);
        assert_eq!(view.get_number_height(), valid_height, "font={font}");
        assert!(view.get_error().contains("Invalid value"));
        assert!(view.get_field_name().contains("Point 32"));
        assert!(view.get_field_name().contains("20 to 20000 Hz"));
    }
    view.window().set_size(slint::PhysicalSize::new(300, 400));
    view.show().unwrap();
    let image = view.window().take_snapshot().unwrap();
    if let Some(root) = std::env::var_os("KOUPHONIC_EQ_GRAPH_SNAPSHOT_ROOT") {
        use std::io::Write;
        let root = std::path::PathBuf::from(root);
        assert!(root.is_absolute());
        let mut raw = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(root.join("headless-error.rgba"))
            .unwrap();
        raw.write_all(image.as_bytes()).unwrap();
        let mut size = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(root.join("headless-error-size.txt"))
            .unwrap();
        write!(size, "{} {}", image.width(), image.height()).unwrap();
    }
}

#[test]
fn eq_component_blank_point_annotations_and_draft_validation_take_no_space() {
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
    use slint::{ComponentHandle, Model, ModelRc, VecModel};
    use std::rc::Rc;
    struct TestPlatform(Rc<MinimalSoftwareWindow>);
    impl slint::platform::Platform for TestPlatform {
        fn create_window_adapter(
            &self,
        ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
            Ok(self.0.clone())
        }
    }
    slint::platform::set_platform(Box::new(TestPlatform(MinimalSoftwareWindow::new(
        RepaintBufferType::ReusedBuffer,
    ))))
    .unwrap();
    let view = EqHarness::new().unwrap();
    view.window().set_size(slint::PhysicalSize::new(760, 600));
    view.show().unwrap();
    view.set_gain_status("Source-specific gain details await a matching processing receipt.".into());
    let scalars = Rc::new(VecModel::from(vec![EqScalarView {
        interactive: true,
        ..Default::default()
    }; 5]));
    view.set_scalars(ModelRc::from(scalars.clone()));
    let height = || {
        view.window().take_snapshot().unwrap();
        view.get_content_height()
    };
    let empty_height = height();
    for count in [1, 8, 31] {
        let points = Rc::new(VecModel::from(
            (1..=count)
                .map(|id| EqPointRow {
                    id: id.to_string().into(),
                    frequency: "1000".into(),
                    ..Default::default()
                })
                .collect::<Vec<_>>(),
        ));
        view.set_points(ModelRc::from(points.clone()));
        let expected = empty_height + count as f32 * (36. + 4.);
        assert_eq!(height(), expected, "{count} rows");

        let mut point = points.row_data(0).unwrap();
        let mut scalar = scalars.row_data(2).unwrap();
        for invalid in [true, false, true, false] {
            point.frequency_invalid = invalid;
            scalar.invalid = invalid;
            points.set_row_data(0, point.clone());
            scalars.set_row_data(2, scalar.clone());
            assert_eq!(height(), expected, "{count} rows, invalid={invalid}");
        }
        point.reason = "Inactive: at or above preview Nyquist frequency".into();
        points.set_row_data(0, point.clone());
        assert!(height() > expected, "visible annotation takes space");
        point.reason = "".into();
        points.set_row_data(0, point);
        assert_eq!(height(), expected, "removed annotation leaves no space");
    }
    view.hide().unwrap();
}

#[test]
fn eq_component_all_32_rows_single_vertical_extent_at_narrow_large_font() {
    use slint::platform::{
        Key, PointerEventButton, WindowEvent,
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
    };
    use slint::private_unstable_api::re_exports::{
        AccessibilityAction, AccessibleRole, AccessibleStringProperty, ItemRc, WindowInner,
    };
    use slint::{ComponentHandle, ModelRc, VecModel};
    use std::{cell::RefCell, rc::Rc};
    struct TestPlatform(Rc<MinimalSoftwareWindow>);
    impl slint::platform::Platform for TestPlatform {
        fn create_window_adapter(
            &self,
        ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
            Ok(self.0.clone())
        }
    }
    let window = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
    slint::platform::set_platform(Box::new(TestPlatform(window.clone()))).unwrap();
    let view = EqHarness::new().unwrap();
    view.set_scalars(ModelRc::new(VecModel::from(vec![EqScalarView {
        interactive: true,
        ..Default::default()
    }])));
    let rows = (0..32)
        .map(|i| EqPointRow {
            id: format!("{}", i + 1).into(),
            frequency: "1000.123456789123".into(),
            gain: "-0.123456789123".into(),
            q: "1.000000000123".into(),
            selected: i == 31,
            ..Default::default()
        })
        .collect::<Vec<_>>();
    view.set_points(ModelRc::from(Rc::new(VecModel::from(rows))));
    view.show().unwrap();
    view.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    let requested = Rc::new(RefCell::new(Vec::new()));
    let selections = requested.clone();
    view.on_select_point(move |id, draft| selections.borrow_mut().push((id, draft)));
    let item = |label: &str| {
        let mut stack = vec![ItemRc::new_root(
            WindowInner::from_pub(view.window()).component(),
        )];
        while let Some(item) = stack.pop() {
            if item
                .accessible_string_property(AccessibleStringProperty::Label)
                .as_deref()
                == Some(label)
            {
                return item;
            }
            let mut child = item.first_child();
            while let Some(item) = child {
                child = item.next_sibling();
                stack.push(item);
            }
        }
        panic!("Missing accessible EQ control: {label}");
    };
    let mut default_height = 0.;
    for (width, height, font) in [(760, 600, 14.), (360, 480, 28.), (300, 400, 36.)] {
        view.set_test_width(width as f32);
        view.set_test_height(height as f32);
        view.window()
            .set_size(slint::PhysicalSize::new(width, height));
        view.set_font_size(font);
        // Reveal both rows directly. At large fonts, the legitimate notices
        // following row 32 can extend beyond a single viewport.
        let last = item("Select control point 32");
        let last_rect = last.geometry();
        let last_y = last.map_to_window(last_rect.origin).y;
        let previous = item("Select control point 31");
        let previous_y = previous.map_to_window(previous.geometry().origin).y;
        view.invoke_reveal(previous_y, last_y + last_rect.size.height - previous_y);
        window.draw_if_needed(|renderer| {
            let mut pixels = vec![slint::Rgb8Pixel::default(); width as usize * height as usize];
            renderer.render(&mut pixels, width as usize);
        });
        println!(
            "requested={width}x{height} font={font} window={:?} content={} viewport={}",
            view.window().size(),
            view.get_content_width(),
            view.get_viewport_height()
        );
        assert_eq!(view.get_point_count(), 32);
        assert!(view.get_content_height() > view.get_viewport_height());
        assert!(view.get_content_width() <= width as f32 + 0.5);
        let checkbox = item("Select control point 32");
        assert!(checkbox.is_visible());
        assert_eq!(checkbox.accessible_role(), AccessibleRole::Checkbox);
        let check = checkbox.geometry();
        let check_origin = checkbox.map_to_window(check.origin);
        let preceding = item("Select control point 31");
        assert!(preceding.is_visible());
        let preceding_y = preceding.map_to_window(preceding.geometry().origin).y;
        assert!((check_origin.y - preceding_y - check.size.height - 4.).abs() < 0.1);
        let field = item("Point 32 frequency in Hz");
        let field_rect = field.geometry();
        let field_origin = field.map_to_window(field_rect.origin);
        assert!((field_origin.x - check_origin.x - check.size.width - 6.).abs() < 0.1);
        assert_eq!(field_origin.y, check_origin.y);
        assert_eq!(field_rect.size.height, check.size.height);
        if font == 14. {
            default_height = check.size.height;
        } else if font == 36. {
            assert!(check.size.height > default_height);
        }

        let delete = item("Delete point 32");
        let delete_rect = delete.geometry();
        let right_edge = delete.map_to_window(delete_rect.origin).x + delete_rect.size.width;
        assert!((view.get_content_width() - right_edge - check_origin.x).abs() < 0.1);

        let position = slint::LogicalPosition::new(
            check_origin.x + check.size.width - 2.,
            check_origin.y + check.size.height - 2.,
        );
        view.window().dispatch_event(WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Left,
        });
        view.window().dispatch_event(WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Left,
        });
        checkbox.accessible_action(&AccessibilityAction::Default);

        // The delete button focuses itself on activation, which starts Tab at the previous row.
        item("Delete point 31").accessible_action(&AccessibilityAction::Default);
        for key in [Key::Tab, Key::Space] {
            view.window()
                .dispatch_event(WindowEvent::KeyPressed { text: key.into() });
            view.window()
                .dispatch_event(WindowEvent::KeyReleased { text: key.into() });
        }
        assert_eq!(
            requested.borrow_mut().drain(..).collect::<Vec<_>>(),
            [
                ("32".into(), false),
                ("32".into(), false),
                ("32".into(), false)
            ]
        );
        assert_eq!(
            checkbox
                .accessible_string_property(AccessibleStringProperty::Checked)
                .as_deref(),
            Some("true")
        );
    }
    view.hide().unwrap();
}
