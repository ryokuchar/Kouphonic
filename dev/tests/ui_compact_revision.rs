// GPL-3.0-only. Compact layout regressions use the actual software components.
use slint::ComponentHandle;
use std::rc::Rc;
slint::slint! {
    import { NotificationEntry, NotificationRow } from "../../src/notification_center.slint";
    import { CardRect, UiColors } from "../../src/workspace.slint";
    import { FieldSettingsEntry } from "../../src/field_settings.slint";
    export component CompactCapture inherits Window {
        preferred-width:624px;preferred-height:600px;min-width:0px;min-height:0px;max-width:10000px;max-height:10000px;
        background:#212021;
        in-out property <float> font-size:14;
        default-font-size:root.font-size * 1px;
        note := NotificationEntry { x:0px;y:0px;width:parent.width;
            row-data:{id:"notice-1",generation:"7",text:"Saved library field mappings need an affected-scope metadata read.",error:false,action:"Apply pending settings",action-token:"apply:7"};
        }
        FieldSettingsEntry { x:0px;y:note.height + 16px;width:parent.width;
            font-size:root.font-size * 1px;row-data:{token:"2",name:"Artist 演奏者",songs:true,sidebar:true,icon-index:1};index:1;count:4;revision:"registry-1";
        }
    }
    export component CompactGeometry inherits Window {
        preferred-width:624px;preferred-height:400px;min-width:0px;min-height:0px;max-width:10000px;max-height:10000px;background:#212021;
        in-out property <float> font-size:14;
        default-font-size:root.font-size * 1px;
        in-out property <string> action:"Apply pending settings";
        in-out property <string> token:"apply:7";
        in-out property <string> notice-id:"notice-1";
        in-out property <string> generation:"7";
        in-out property <string> message:"Full notification 音楽";
        in-out property <string> revision:"registry-1";
        in-out property <bool> locked;
        out property <CardRect> text-rect:note.text-rect;
        out property <CardRect> action-rect:note.action-rect;
        out property <CardRect> dismiss-rect:note.dismiss-rect;
        out property <CardRect> edit-rect:field.edit-rect;
        out property <CardRect> delete-rect:field.delete-rect;
        out property <CardRect> icon-rect:field.icon-rect;
        out property <float> note-height:note.height / 1px;
        out property <float> field-height:field.height / 1px;
        out property <float> field-y:field.y / 1px;
        out property <float> glyph-size:field.control-glyph-size / 1px;
        out property <float> checkbox-size:field.checkbox-size / 1px;
        out property <bool> compact-icons:note.compact-icons;
        out property <string> visible-action:note.visible-action;
        out property <string> action-name:note.action-accessible-name;
        out property <bool> action-enabled:note.action-enabled;
        out property <string> full-message:note.full-message;
        out property <float> message-x:note.message-x / 1px;
        out property <float> message-width:note.message-width / 1px;
        out property <color> focus-color:UiColors.focus;
        callback invoked(string,string);
        callback edited;
        callback deleted;
        callback moved(int);
        public function focus-message() {note.focus-control(0);}
        public function focus-action() { note.focus-control(1); }
        public function focus-handle() { field.focus-row(); }
        note := NotificationEntry {
            x:0px;y:0px;width:parent.width;
            row-data:{id:root.notice-id,generation:root.generation,text:root.message,error:true,action:root.action,action-token:root.token};
            action(id,token) => { root.invoked(id,token); }
        }
        field := FieldSettingsEntry {
            x:0px;y:note.height + 16px;width:parent.width;font-size:root.font-size * 1px;
            row-data:{token:"2",name:"Artist 演奏者",songs:true,sidebar:true,icon-index:1,locked:root.locked};
            index:1;count:4;revision:root.revision;
            edit => { root.edited(); } delete => { root.deleted(); } move(index) => { root.moved(index); }
        }
    }

}
fn platform() {
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
    struct Platform;
    impl slint::platform::Platform for Platform {
        fn create_window_adapter(
            &self,
        ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
            Ok(MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer))
        }
    }
    slint::platform::set_platform(Box::new(Platform)).unwrap();
}
fn settle(view: &impl ComponentHandle) {
    slint::platform::update_timers_and_animations();
    let _ = view.window().take_snapshot().unwrap();
    slint::platform::update_timers_and_animations();
    let _ = view.window().take_snapshot().unwrap();
}
#[test]
fn compact_revision_capture_actual_current_components() {
    platform();
    let view = CompactCapture::new().unwrap();
    view.show().unwrap();
    for font in [14., 40.] {
        view.set_font_size(font);
        view.window().set_size(slint::PhysicalSize::new(
            624,
            if font == 14. { 441 } else { 900 },
        ));
        settle(&view);
        if let Some(output) = std::env::var_os("KOUPHONIC_UI_COMPACT_CAPTURE") {
            let output = std::path::PathBuf::from(output);
            assert!(output.is_absolute());
            let path = output.join(format!("layout-font-{}.png", font as u32));
            assert!(!path.exists());
            let pixels = view.window().take_snapshot().unwrap();
            image::save_buffer(
                &path,
                pixels.as_bytes(),
                pixels.width(),
                pixels.height(),
                image::ColorType::Rgba8,
            )
            .unwrap();
        }
    }
    view.hide().unwrap();
}

fn show(view: &impl ComponentHandle, width: u32, height: u32) {
    view.window()
        .set_size(slint::PhysicalSize::new(width, height));
    view.show().unwrap();
    settle(view);
}
fn key(view: &impl ComponentHandle, key: slint::platform::Key) {
    use slint::platform::WindowEvent;
    view.window()
        .dispatch_event(WindowEvent::KeyPressed { text: key.into() });
    view.window()
        .dispatch_event(WindowEvent::KeyReleased { text: key.into() });
    settle(view);
}
fn pointer(view: &impl ComponentHandle, pos: slint::LogicalPosition, down: bool) {
    use slint::platform::{PointerEventButton, WindowEvent};
    view.window()
        .dispatch_event(WindowEvent::PointerMoved { position: pos });
    view.window().dispatch_event(if down {
        WindowEvent::PointerPressed {
            position: pos,
            button: PointerEventButton::Left,
        }
    } else {
        WindowEvent::PointerReleased {
            position: pos,
            button: PointerEventButton::Left,
        }
    });
    settle(view);
}
#[test]
fn compact_revision_notifications_keep_one_band_short_names_and_full_content() {
    platform();
    let view = CompactGeometry::new().unwrap();
    let full = "Full message 音楽. ".repeat(180);
    view.set_message(full.clone().into());
    for font in [10., 14., 40.] {
        view.set_font_size(font);
        for width in [320, 624, 1400] {
            show(&view, width, 500);
            let text = view.get_text_rect();
            let action = view.get_action_rect();
            let dismiss = view.get_dismiss_rect();
            assert!(text.width > 0.);
            assert!(text.x >= 6., "notification text has a modest left inset");
            assert!(text.x + text.width <= action.x + 0.1);
            assert!(action.x + action.width <= dismiss.x + 0.1);
            assert!(dismiss.x + dismiss.width <= width as f32 + 0.1);
            assert!((text.y - action.y).abs() < 0.1);
            assert!((action.y - dismiss.y).abs() < 0.1);
            assert!((text.height - action.height).abs() < 0.1);
            assert!((action.height - dismiss.height).abs() < 0.1);
            assert!(view.get_note_height() <= font * 2. + 20.);
            assert_eq!(view.get_full_message(), full);
            assert_eq!(view.get_visible_action(), "Reload");
            assert_eq!(view.get_action_name(), "Apply pending settings");
            if font == 40. && width == 320 {
                assert!(view.get_compact_icons());
            }
            if font == 14. && width == 624 {
                assert!(!view.get_compact_icons());
            }
        }
    }
    for (action, label, enabled) in [
        ("Retry remaining", "Retry", true),
        ("Cancel", "Cancel", true),
        ("Waiting for retirement", "Wait", false),
        ("Acknowledge and exit", "Exit", true),
    ] {
        view.set_action(action.into());
        settle(&view);
        assert_eq!(view.get_visible_action(), label);
        assert_eq!(view.get_action_name(), action);
        assert_eq!(view.get_action_enabled(), enabled);
    }
    view.set_font_size(40.);
    show(&view, 320, 500);
    view.invoke_focus_message();
    key(&view, slint::platform::Key::Control);
    let text = view.get_text_rect();
    let action = view.get_action_rect();
    let focus = view.get_focus_color();
    let image = view.window().take_snapshot().unwrap();
    let y = (text.y + text.height / 2.) as usize;
    let line = &image.as_bytes()[y * image.width() as usize * 4..];
    let is_focus = |x: usize| {
        line[x * 4..][..4] == [focus.red(), focus.green(), focus.blue(), focus.alpha()]
    };
    let left = (0..action.x as usize).find(|&x| is_focus(x)).unwrap() as f32;
    let right = (0..action.x as usize).rfind(|&x| is_focus(x)).unwrap() as f32 + 1.;
    assert!((left - action.y).abs() <= 1., "frame aligns with row padding");
    assert!(left < text.x && right > text.x + text.width);
    assert!(((text.x - left) - (right - (text.x + text.width))).abs() <= 2.);
    key(&view, slint::platform::Key::End);
    assert!(view.get_message_x() < 0.);
    assert!(
        (view.get_message_x() + view.get_message_width() - view.get_text_rect().width).abs() < 0.2
    );
    key(&view, slint::platform::Key::Home);
    assert_eq!(view.get_message_x(), 0.);
    key(&view, slint::platform::Key::RightArrow);
    assert!(view.get_message_x() < 0.);
    key(&view, slint::platform::Key::LeftArrow);
    assert_eq!(view.get_message_x(), 0.);
    view.set_action("".into());
    settle(&view);
    assert_eq!(view.get_action_rect().width, 0.);
    assert!(!view.get_action_enabled());
    view.hide().unwrap();
}
#[test]
fn compact_revision_field_metrics_scale_without_model_replacement_and_buttons_align() {
    platform();
    let view = CompactGeometry::new().unwrap();
    for width in [320, 624, 1400] {
        let mut previous = None;
        for font in [10., 14., 40.] {
            view.set_font_size(font);
            show(&view, width, 600);
            let edit = view.get_edit_rect();
            let delete = view.get_delete_rect();
            let icon = view.get_icon_rect();
            let height = view.get_field_height();
            for rect in [&edit, &delete, &icon] {
                assert!(rect.x >= -0.1 && rect.y >= -0.1);
                assert!(rect.x + rect.width <= width as f32 + 0.1);
                assert!(rect.y + rect.height <= height + 0.1);
            }
            assert!((edit.y - delete.y).abs() < 0.1);
            assert!((edit.height - delete.height).abs() < 0.1);
            assert!(edit.x + edit.width < delete.x);
            assert!(view.get_glyph_size() <= edit.width + 0.1);
            assert!(view.get_glyph_size() < edit.height);
            if let Some((old_height, old_icon, old_glyph, old_check)) = previous {
                assert!(height > old_height);
                assert!(icon.width > old_icon);
                assert!(view.get_glyph_size() > old_glyph);
                assert!(view.get_checkbox_size() > old_check);
            }
            previous = Some((
                height,
                icon.width,
                view.get_glyph_size(),
                view.get_checkbox_size(),
            ));
        }
    }
    view.hide().unwrap();
}
#[test]
fn compact_revision_pointer_keyboard_and_stale_presses_retain_exact_authority() {
    use std::cell::{Cell, RefCell};
    platform();
    let view = CompactGeometry::new().unwrap();
    show(&view, 624, 500);
    let calls = Rc::new(RefCell::new(Vec::new()));
    let c = calls.clone();
    view.on_invoked(move |id, token| c.borrow_mut().push((id, token)));
    view.invoke_focus_action();
    key(&view, slint::platform::Key::Return);
    assert_eq!(calls.borrow()[0].0, "notice-1");
    assert_eq!(calls.borrow()[0].1, "apply:7");
    let action = view.get_action_rect();
    let pos =
        slint::LogicalPosition::new(action.x + action.width / 2., action.y + action.height / 2.);
    pointer(&view, pos, true);
    view.set_generation("8".into());
    pointer(&view, pos, false);
    assert_eq!(calls.borrow().len(), 1);
    let edits = Rc::new(Cell::new(0));
    let c = edits.clone();
    view.on_edited(move || c.set(c.get() + 1));
    let deletes = Rc::new(Cell::new(0));
    let c = deletes.clone();
    view.on_deleted(move || c.set(c.get() + 1));
    for font in [10., 40.] {
        view.set_font_size(font);
        show(&view, 624, 600);
        let edit = view.get_edit_rect();
        let pos = slint::LogicalPosition::new(
            edit.x + edit.width / 2.,
            view.get_field_y() + edit.y + edit.height / 2.,
        );
        pointer(&view, pos, true);
        pointer(&view, pos, false);
    }
    assert_eq!(edits.get(), 2);
    let delete = view.get_delete_rect();
    let pos = slint::LogicalPosition::new(
        delete.x + delete.width / 2.,
        view.get_field_y() + delete.y + delete.height / 2.,
    );
    pointer(&view, pos, true);
    view.set_revision("registry-2".into());
    pointer(&view, pos, false);
    assert_eq!(deletes.get(), 0);
    let moves = Rc::new(RefCell::new(Vec::new()));
    let c = moves.clone();
    view.on_moved(move |to| c.borrow_mut().push(to));
    view.invoke_focus_handle();
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed {
            text: slint::platform::Key::Control.into(),
        });
    key(&view, slint::platform::Key::DownArrow);
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyReleased {
            text: slint::platform::Key::Control.into(),
        });
    assert_eq!(*moves.borrow(), vec![2]);
    view.hide().unwrap();
}
