//! GPL-3.0-only. Actual root visuals/focus plus the production observer reducer.
//! MinimalSoftwareWindow cannot deliver Winit events: the exact native adapter
//! classifier/observer is called before dispatched software input explicitly.
use super::*;
use crate::ui::{ContinuousListModel, ContinuousModel};
use slint::{
    ModelRc,
    platform::{Key, WindowEvent as SoftwareEvent},
    private_unstable_api::re_exports::{
        AccessibleStringProperty as P, FocusReason, FocusScope, ItemRc, WindowInner,
    },
};

fn settle(view: &MainWindow) -> slint::SharedPixelBuffer<slint::Rgba8Pixel> {
    for _ in 0..3 {
        slint::platform::update_timers_and_animations();
        let _ = view.window().take_snapshot().unwrap();
    }
    view.window().take_snapshot().unwrap()
}
fn item(view: &MainWindow, label: &str) -> ItemRc {
    let mut stack = vec![ItemRc::new_root(
        WindowInner::from_pub(view.window()).component(),
    )];
    while let Some(node) = stack.pop() {
        if node.is_visible()
            && node.is_accessible()
            && node
                .accessible_string_property(P::Label)
                .is_some_and(|v| v == label)
        {
            return node;
        }
        let mut child = node.first_child();
        while let Some(node) = child {
            child = node.next_sibling();
            stack.push(node);
        }
    }
    panic!("Missing root AX label {label}")
}
fn focus(view: &MainWindow, label: &str) {
    let mut stack = vec![item(view, label)];
    while let Some(node) = stack.pop() {
        if node.clone().downcast::<FocusScope>().is_some() {
            WindowInner::from_pub(view.window()).set_focus_item(
                &node,
                true,
                FocusReason::Programmatic,
            );
            return;
        }
        let mut child = node.first_child();
        while let Some(node) = child {
            child = node.next_sibling();
            stack.push(node);
        }
    }
    panic!("Missing actual focus scope {label}")
}
fn raw_focus(view: &MainWindow) -> ItemRc {
    WindowInner::from_pub(view.window())
        .focus_item
        .borrow()
        .upgrade()
        .expect("actual logical focus")
}
fn blue(image: &slint::SharedPixelBuffer<slint::Rgba8Pixel>) -> usize {
    image
        .as_slice()
        .iter()
        .filter(|p| p.r == 77 && p.g == 192 && p.b == 253)
        .count()
}
fn stroke(view: &MainWindow, label: &str) -> usize {
    let node = item(view, label);
    let rect = node.geometry();
    let origin = node.map_to_window(rect.origin);
    let image = settle(view);
    let (x, y, w, h) = (
        origin.x.round() as usize,
        origin.y.round() as usize,
        rect.size.width.round() as usize,
        rect.size.height.round() as usize,
    );
    (y..y + h)
        .flat_map(|py| (x..x + w).map(move |px| (px, py)))
        .filter(|(px, py)| *px < x + 3 || *px >= x + w - 3 || *py < y + 3 || *py >= y + h - 3)
        .filter(|(px, py)| {
            if *px >= image.width() as usize || *py >= image.height() as usize {
                return false;
            }
            let p = image.as_slice()[*py * image.width() as usize + *px];
            p.r == 77 && p.g == 192 && p.b == 253
        })
        .count()
}
fn underline(view: &MainWindow, label: &str) -> Vec<slint::Rgba8Pixel> {
    let node = item(view, label);
    let rect = node.geometry();
    let origin = node.map_to_window(rect.origin);
    let image = settle(view);
    let (x, y, w, h) = (
        origin.x.round() as usize,
        origin.y.round() as usize,
        rect.size.width.round() as usize,
        rect.size.height.round() as usize,
    );
    (y + h - 4..y + h)
        .flat_map(|py| (x..x + w).map(move |px| (px, py)))
        .map(|(px, py)| image.as_slice()[py * image.width() as usize + px])
        .collect()
}
#[test]
fn original_root_modality_focus_pixels_artwork_and_retired_observer() {
    for current in [false, true] {
        assert!(!reduce(current, Input::Pointer));
        assert!(reduce(current, Input::KeyPress));
        assert_eq!(reduce(current, Input::Other), current);
    }
    for synthetic in [false, true] {
        assert_eq!(
            key_input(ElementState::Pressed, synthetic),
            if synthetic {
                Input::Other
            } else {
                Input::KeyPress
            }
        );
        assert_eq!(key_input(ElementState::Released, synthetic), Input::Other);
    }
    let view = crate::ui::tests::isolated_component();
    crate::ui::configure_window_palette(&view);
    view.set_ready(true);
    view.set_motion_speed_index(3);
    view.set_rail_choice(1);
    let model = Rc::new(ContinuousModel::new());
    model
        .update(1000, kouphonic::page::PageStamp::default(), &[], [0, 128])
        .unwrap();
    view.set_rows(ModelRc::from(Rc::new(ContinuousListModel(model.clone()))));
    view.set_song_data(ModelRc::from(model));
    view.show().unwrap();
    view.window().set_size(slint::LogicalSize::new(1280., 800.));
    view.set_shown_scene(view.get_target_scene());
    let attachment = attach(&view);
    let observer = observer(&view, &attachment);
    assert!(view.global::<FocusPolicy>().get_keyboard_focus_visible());
    view.invoke_focus_sort(0);
    let visible = blue(&settle(&view));
    let raw = raw_focus(&view);
    let device = slint::winit_030::winit::event::DeviceId::dummy();
    assert_eq!(
        observer.native_event(&WindowEvent::CursorMoved {
            device_id: device,
            position: (0., 0.).into()
        }),
        EventResult::Propagate
    );
    let hidden = blue(&settle(&view));
    assert!(visible > hidden + 10);
    assert_eq!(raw_focus(&view), raw);
    view.invoke_focus_sort(0);
    assert!(
        !view.global::<FocusPolicy>().get_keyboard_focus_visible(),
        "Programmatic focus must not invent keyboard provenance"
    );
    assert_eq!(observer.observe(Input::KeyPress), EventResult::Propagate);
    assert_eq!(blue(&settle(&view)), visible);
    assert_eq!(raw_focus(&view), raw);
    for event in [
        WindowEvent::CursorEntered { device_id: device },
        WindowEvent::CursorLeft { device_id: device },
    ] {
        assert_eq!(observer.native_event(&event), EventResult::Propagate);
        assert!(
            view.global::<FocusPolicy>().get_keyboard_focus_visible(),
            "Window boundary changes alone are not pointer movement"
        );
        assert_eq!(raw_focus(&view), raw);
    }
    assert_eq!(
        observer.native_event(&WindowEvent::MouseWheel {
            device_id: device,
            delta: slint::winit_030::winit::event::MouseScrollDelta::LineDelta(0., -1.),
            phase: slint::winit_030::winit::event::TouchPhase::Moved
        }),
        EventResult::Propagate
    );
    view.window().dispatch_event(SoftwareEvent::PointerMoved {
        position: slint::LogicalPosition::new(0., 0.),
    });
    assert_eq!(raw_focus(&view), raw);
    assert!(!view.global::<FocusPolicy>().get_keyboard_focus_visible());
    assert_eq!(
        observer.native_event(&WindowEvent::Focused(true)),
        EventResult::Propagate
    );
    assert!(!view.global::<FocusPolicy>().get_keyboard_focus_visible());
    // Shared TableCheckFace and header focus change pixels without changing AX
    // state or actual scope. No check gesture/command authority is substituted.
    drop(raw);
    focus(&view, "Select all songs");
    observer.observe(Input::KeyPress);
    let visible = blue(&settle(&view));
    let raw = raw_focus(&view);
    let checked = item(&view, "Select all songs").accessible_string_property(P::Checked);
    observer.observe(Input::Pointer);
    let hidden = blue(&settle(&view));
    assert!(visible > hidden + 10);
    assert_eq!(raw_focus(&view), raw);
    assert_eq!(
        item(&view, "Select all songs").accessible_string_property(P::Checked),
        checked
    );
    // A genuine dispatched key continues through normal Slint delivery.
    observer.observe(Input::KeyPress);
    crate::ui::tests::key(&view, Key::Tab);
    assert!(view.global::<FocusPolicy>().get_keyboard_focus_visible());
    {
        view.invoke_navigate(2);
        view.set_settings_category(2);
        let _ = settle(&view); // Complete the category's normal focus transfer first.
        view.invoke_focus_settings_field(0);
        let _ = settle(&view);
        assert_eq!(
            view.get_settings_focused_field(),
            0,
            "Actual editable field must own focus before sampling its underline"
        );
        let standard_raw = raw_focus(&view);
        let value = view.get_large_font_size();
        let visible = underline(&view, "Large text (titles)");
        observer.observe(Input::Pointer);
        let hidden = underline(&view, "Large text (titles)");
        assert!(
            visible != hidden,
            "Actual standard editable focus underline must use the same root policy"
        );
        assert_eq!(raw_focus(&view), standard_raw);
        assert_eq!(view.get_large_font_size(), value);
        observer.observe(Input::KeyPress);
        crate::ui::tests::key(&view, Key::UpArrow);
        assert_eq!(view.get_large_font_size(), value + 1);
        assert_eq!(
            observer.native_event(&WindowEvent::MouseInput {
                device_id: device,
                state: ElementState::Pressed,
                button: slint::winit_030::winit::event::MouseButton::Left
            }),
            EventResult::Propagate
        );
        assert_eq!(raw_focus(&view), standard_raw);
        assert!(!view.global::<FocusPolicy>().get_keyboard_focus_visible());
        assert_eq!(
            observer.native_event(&WindowEvent::Touch(slint::winit_030::winit::event::Touch {
                device_id: device,
                phase: slint::winit_030::winit::event::TouchPhase::Started,
                location: (0., 0.).into(),
                force: None,
                id: 0
            })),
            EventResult::Propagate
        );
        view.invoke_navigate(0);
        let _ = settle(&view); // Finish normal visit retirement before card input.
        assert!(!view.global::<FocusPolicy>().get_keyboard_focus_visible());
    }
    println!(
        "MODALITY root header/check/editable legs passed; real key edit and pointer/touch neutral focus preserved"
    );
    observer.observe(Input::Pointer);
    view.invoke_toggle_artwork();
    view.set_shown_scene(view.get_target_scene());
    let _ = settle(&view);
    assert!(view.get_artwork_expanded());
    let expanded = stroke(&view, "Hide lyrics");
    assert!(
        expanded > 20,
        "Expanded Artwork semantic stroke survives pointer provenance"
    );
    observer.observe(Input::KeyPress);
    assert_eq!(stroke(&view, "Hide lyrics"), expanded);
    observer.observe(Input::Pointer);
    view.invoke_toggle_artwork();
    view.set_shown_scene(view.get_target_scene());
    let _ = settle(&view);
    assert!(!view.get_artwork_expanded());
    assert!(view.get_artwork_focused());
    assert_eq!(stroke(&view, "Show lyrics"), 0);
    observer.observe(Input::KeyPress);
    assert!(stroke(&view, "Show lyrics") > 20);
    observer.observe(Input::Pointer);
    assert_eq!(stroke(&view, "Show lyrics"), 0);
    attachment.retire();
    observer.observe(Input::KeyPress);
    assert!(!view.global::<FocusPolicy>().get_keyboard_focus_visible());
    view.hide().unwrap();
    drop(raw);
    drop(attachment);
    drop(view);
    assert!(observer.view.upgrade().is_none());
    assert_eq!(observer.observe(Input::KeyPress), EventResult::Propagate);
    println!(
        "MODALITY root=actual native-classifier=cursor+wheel+activation propagation=unchanged focus+AX=preserved shared-checkbox=pixels-gated artwork=semantic-independent observer-retirement=weak native-delivery=unverified"
    );
}
