//! Actual Slint panel and checkbox, using a headless software window only.
slint::slint! {
    import { EqPanel, EqScalarView, EqGraphTick } from "../../src/eq_panel.slint";
    export component EqPanelHarness inherits Window {
        width: 760px; height: 640px;
        in property <length> text-size: 14px;
        default-font-size: root.text-size;
        in-out property <bool> bypassed;
        in-out property <bool> edit-available: true;
        in property <[string]> profile-names;
        in property <[EqScalarView]> scalars;
        in property <[EqGraphTick]> graph-ticks;
        out property <length> plot-y: panel.plot-y;
        out property <length> plot-height: panel.plot-height;
        callback request(bool);
        out property <bool> checkbox-checked: panel.processing-checkbox-checked;
        out property <bool> checkbox-focused: panel.processing-checkbox-focused;
        public function focus-checkbox() { panel.focus-processing(); }
        public function show-graph() { panel.show-graph(); }
        panel := EqPanel {
            width: parent.width; height: parent.height; available: true;
            processing-bypassed: root.bypassed; processing-edit-available: root.edit-available;
            profile-names: root.profile-names;
            profile-index: 0;
            scalars: root.scalars;
            graph-ticks: root.graph-ticks;
            processing-bypass-requested(value) => { root.request(value); }
        }
    }
}

fn software_view() -> EqPanelHarness {
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
    use std::rc::Rc;
    struct Platform(Rc<MinimalSoftwareWindow>);
    impl slint::platform::Platform for Platform {
        fn create_window_adapter(
            &self,
        ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
            Ok(self.0.clone())
        }
    }
    slint::platform::set_platform(Box::new(Platform(MinimalSoftwareWindow::new(
        RepaintBufferType::ReusedBuffer,
    ))))
    .unwrap();
    EqPanelHarness::new().unwrap()
}

#[test]
fn top_bypass_checkbox_space_requests_owner_state_and_rehydrates_without_false_save() {
    use slint::platform::WindowEvent;
    use slint::{ComponentHandle, ModelRc, VecModel};
    use std::{cell::RefCell, rc::Rc};

    let view = software_view();
    view.window().set_size(slint::PhysicalSize::new(760, 640));
    let mut scalar = EqScalarView::default();
    scalar.interactive = true;
    view.set_scalars(ModelRc::from(Rc::new(VecModel::from(vec![scalar]))));
    let requests = Rc::new(RefCell::new(Vec::new()));
    let received = requests.clone();
    view.on_request(move |value| received.borrow_mut().push(value));
    view.show().unwrap();
    let _ = view.window().take_snapshot().unwrap();
    assert!(!view.get_checkbox_checked(), "Default is unchecked");
    view.invoke_focus_checkbox();
    assert!(view.get_checkbox_focused());
    let space = || {
        view.window()
            .dispatch_event(WindowEvent::KeyPressed { text: " ".into() });
        view.window()
            .dispatch_event(WindowEvent::KeyReleased { text: " ".into() });
    };
    space();
    assert_eq!(*requests.borrow(), vec![true]);
    assert!(
        !view.get_checkbox_checked(),
        "Intent cannot replace durable owner projection"
    );
    view.set_bypassed(true);
    slint::platform::update_timers_and_animations();
    let _ = view.window().take_snapshot().unwrap();
    assert!(view.get_checkbox_checked());
    space();
    assert_eq!(*requests.borrow(), vec![true, false]);
    assert!(
        view.get_checkbox_checked(),
        "Refused or pending request preserves saved state"
    );
    view.set_edit_available(false);
    space();
    assert_eq!(*requests.borrow(), vec![true, false]);
    view.set_bypassed(false);
    slint::platform::update_timers_and_animations();
    let _ = view.window().take_snapshot().unwrap();
    assert!(!view.get_checkbox_checked());
    view.hide().unwrap();
}

#[test]
fn profile_buttons_and_db_ticks_align_at_regular_and_large_text_sizes() {
    use slint::private_unstable_api::re_exports::{AccessibleStringProperty, ItemRc, WindowInner};
    use slint::{ComponentHandle, ModelRc, VecModel};
    use std::rc::Rc;

    let view = software_view();
    view.window().set_size(slint::LogicalSize::new(1000., 950.));
    let settings = kouphonic::settings::Settings::default();
    let names = settings
        .eq
        .profiles
        .as_slice()
        .iter()
        .map(|profile| slint::SharedString::from(profile.name.as_str()))
        .collect::<Vec<_>>();
    view.set_profile_names(ModelRc::from(Rc::new(VecModel::from(names))));
    let scalar = EqScalarView {
        interactive: true,
        ..Default::default()
    };
    view.set_scalars(ModelRc::from(Rc::new(VecModel::from(vec![scalar]))));
    view.set_graph_ticks(ModelRc::from(Rc::new(VecModel::from(vec![
        EqGraphTick {
            label: "+24 dB".into(),
            y: 0.0,
        },
        EqGraphTick {
            label: "0 dB".into(),
            y: 0.5,
        },
        EqGraphTick {
            label: "-24 dB".into(),
            y: 1.0,
        },
    ]))));
    view.show().unwrap();

    let geometry = |label| {
        let mut pending = vec![ItemRc::new_root(
            WindowInner::from_pub(view.window()).component(),
        )];
        while let Some(item) = pending.pop() {
            if item.is_visible()
                && item
                    .accessible_string_property(AccessibleStringProperty::Label)
                    .as_deref()
                    == Some(label)
            {
                let rect = item.geometry();
                return (item.map_to_window(rect.origin).y, rect.size.height);
            }
            let mut child = item.first_child();
            while let Some(item) = child {
                child = item.next_sibling();
                pending.push(item);
            }
        }
        panic!("Missing panel item: {label}");
    };

    for size in [14., 36.] {
        view.set_text_size(size);
        view.invoke_focus_checkbox();
        let _ = view.window().take_snapshot().unwrap();
        let profile = geometry("EQ profile");
        for label in ["Edit profile", "Delete profile", "New profile"] {
            assert_eq!(geometry(label), profile, "{label} at {size}px");
        }

        view.invoke_show_graph();
        let _ = view.window().take_snapshot().unwrap();
        for (label, position) in [("+24 dB", 0.0), ("0 dB", 0.5), ("-24 dB", 1.0)] {
            let (y, height) = geometry(label);
            let center = y + height / 2.0;
            let tick = view.get_plot_y() + position * view.get_plot_height();
            assert!(
                (center - tick).abs() <= 0.5,
                "{label} at {size}px: {center} vs {tick}"
            );
        }
    }
    view.hide().unwrap();
}
