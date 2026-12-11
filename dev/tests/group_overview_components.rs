//! Current shared overview components on a software adapter, no desktop window.
use slint::{ComponentHandle, ModelRc, VecModel};
use std::{cell::RefCell, rc::Rc};
slint::slint! {
    import {FieldGroupBrowser,GroupValueRow} from "../../src/field_group_browser.slint";
    export component BulkOverviewHarness inherits Window {
        preferred-width:624px;preferred-height:560px;min-width:0px;min-height:0px;max-width:20000px;max-height:20000px;
        in-out property <float> font-size:14;default-font-size:root.font-size * 1px;
        in property <[GroupValueRow]> rows;
        in-out property <string> check-display:"checks:1";
        in-out property <bool> pending;
        out property <int> focused:browser.focused-value;
        out property <int> region:browser.focused-region;
        out property <bool> pending-focus:browser.focus-transfer-pending;
        out property <int> first-realized:browser.first-realized-value;
        out property <float> focus-top:browser.focused-control-rect.y / 1px;
        out property <float> focus-height:browser.focused-control-rect.height / 1px;
        out property <float> body-height:browser.body-rect.height / 1px;
        out property <float> body-y:browser.body-rect.y / 1px;
        out property <float> unit:browser.row-unit / 1px;
        callback checked(string,bool,string);
        callback opened(string);
        callback bulk(int);
        callback row-action(string,int);
        public function focus-check(index:int) {browser.focus-control(index,4);}
        public function focus-name(index:int) {browser.focus-value(index);}
        browser := FieldGroupBrowser {
            width:parent.width;height:parent.height;values:root.rows;field-token:"2";field-label:"Artist";scope:"navigation:1";display:"page:1";available:true;
            checks-enabled:true;selection-ready:!root.pending;selection-pending:root.pending;check-display:root.check-display;
            checked-count:2;total-count:260;selection-partial:true;bulk-available:true;shuffle-available:true;font-size:root.font-size * 1px;
            group-checked(token,desired,display)=>{root.checked(token,desired,display);}
            group-opened(token,scope,display)=>{root.opened(token);}
            bulk-action(action,display)=>{root.bulk(action);}
            group-action(token,action,scope,display)=>{root.row-action(token,action);}
        }
    }
}
fn render(view: &BulkOverviewHarness, width: u32, height: u32) {
    view.window()
        .set_size(slint::PhysicalSize::new(width, height));
    view.show().unwrap();
    slint::platform::update_timers_and_animations();
    let _ = view.window().take_snapshot().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(2));
    slint::platform::update_timers_and_animations();
    let _ = view.window().take_snapshot().unwrap();
}
fn key(view: &BulkOverviewHarness, key: slint::platform::Key) {
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed { text: key.into() });
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyReleased { text: key.into() });
}
fn settle_focus(view: &BulkOverviewHarness, width: u32, height: u32) {
    for _ in 0..24 {
        render(view, width, height);
        if !view.get_pending_focus() {
            return;
        }
    }
    panic!(
        "Focus transfer did not acknowledge: row={} region={} first={}",
        view.get_focused(),
        view.get_region(),
        view.get_first_realized()
    );
}
fn focus_check(view: &BulkOverviewHarness, index: i32, width: u32, height: u32) {
    view.invoke_focus_check(index);
    settle_focus(view, width, height);
    assert_eq!(view.get_focused(), index);
    assert_eq!(view.get_region(), 4);
}
#[test]
fn bulk_integration_component_checkbox_keyboard_offscreen_and_footer_navigation() {
    use slint::platform::{Key, PointerEventButton, WindowEvent};
    struct Platform;
    impl slint::platform::Platform for Platform {
        fn create_window_adapter(
            &self,
        ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
            Ok(
                slint::platform::software_renderer::MinimalSoftwareWindow::new(
                    slint::platform::software_renderer::RepaintBufferType::ReusedBuffer,
                ),
            )
        }
    }
    slint::platform::set_platform(Box::new(Platform)).unwrap();
    let view = BulkOverviewHarness::new().unwrap();
    view.set_rows(ModelRc::new(VecModel::from(
        (1..=128)
            .map(|id| GroupValueRow {
                token: id.to_string().into(),
                label: format!("Generated group {id}").into(),
                count: "3".into(),
                check_known: true,
                ..Default::default()
            })
            .collect::<Vec<_>>(),
    )));
    let checks = Rc::new(RefCell::new(Vec::new()));
    let output = checks.clone();
    view.on_checked(move |token, desired, display| {
        output
            .borrow_mut()
            .push((token.to_string(), desired, display.to_string()))
    });
    let opens = Rc::new(RefCell::new(Vec::new()));
    let output = opens.clone();
    view.on_opened(move |token| output.borrow_mut().push(token.to_string()));
    let bulk = Rc::new(RefCell::new(Vec::new()));
    let output = bulk.clone();
    view.on_bulk(move |action| output.borrow_mut().push(action));
    let row_actions = Rc::new(RefCell::new(Vec::new()));
    let output = row_actions.clone();
    view.on_row_action(move |token, action| output.borrow_mut().push((token.to_string(), action)));
    for (font, width, height) in [(14., 624, 560), (40., 320, 760)] {
        view.set_font_size(font);
        render(&view, width, height);
        view.window()
            .dispatch_event(WindowEvent::WindowActiveChanged(true));
        focus_check(&view, 0, width, height);
        key(&view, Key::Space);
        assert_eq!(checks.borrow().last().unwrap().0, "1");
        assert!(opens.borrow().is_empty());
        focus_check(&view, 127, width, height);
        eprintln!(
            "offscreen focus: index={} region={} pending={} first={} top={} height={} body={}",
            view.get_focused(),
            view.get_region(),
            view.get_pending_focus(),
            view.get_first_realized(),
            view.get_focus_top(),
            view.get_focus_height(),
            view.get_body_height()
        );
        key(&view, Key::Space);
        assert_eq!(checks.borrow().last().unwrap().0, "128");
        assert_eq!(view.get_focused(), 127);
        assert!(
            view.get_focus_top() >= -0.5
                && view.get_focus_top() + view.get_focus_height().min(view.get_body_height())
                    <= view.get_body_height() + 0.5
        );
        view.invoke_focus_name(1);
        settle_focus(&view, width, height);
        let before = checks.borrow().len();
        key(&view, Key::Return);
        assert_eq!(opens.borrow().last().unwrap(), "2");
        assert_eq!(checks.borrow().len(), before);
        opens.borrow_mut().clear();
        focus_check(&view, 0, width, height);
        let position = slint::LogicalPosition::new(
            12. + view.get_unit() / 2.,
            view.get_body_y() + view.get_focus_top() + view.get_unit() / 2.,
        );
        view.window().dispatch_event(WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Left,
        });
        view.set_check_display(format!("checks:{font}").into());
        let before = checks.borrow().len();
        view.window().dispatch_event(WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Left,
        });
        assert_eq!(
            checks.borrow().len(),
            before,
            "held press must not acquire successor checkbox proof"
        );
        view.set_pending(true);
        render(&view, width, height);
        key(&view, Key::Space);
        assert_eq!(checks.borrow().len(), before);
        view.set_pending(false);
        render(&view, width, height);
        key(&view, Key::Space);
        assert_eq!(
            checks.borrow().len(),
            before + 1,
            "current checkbox focus survives pending projection"
        );
        assert_eq!(checks.borrow().last().unwrap().0, "1");
        focus_check(&view, 127, width, height);
        view.window().dispatch_event(WindowEvent::KeyPressed {
            text: Key::Shift.into(),
        });
        key(&view, Key::Tab);
        view.window().dispatch_event(WindowEvent::KeyReleased {
            text: Key::Shift.into(),
        });
        settle_focus(&view, width, height);
        key(&view, Key::Return);
        assert_eq!(view.get_focused(), 126);
        assert_eq!(row_actions.borrow().last(), Some(&("127".to_string(), 3)));
        focus_check(&view, 127, width, height);
        for _ in 0..5 {
            key(&view, Key::Tab);
            settle_focus(&view, width, height);
        }
        key(&view, Key::Return);
        assert_eq!(
            bulk.borrow().last(),
            Some(&1),
            "last-row Tab reaches the first bulk action"
        );
        for expected in [0, 3] {
            key(&view, Key::Tab);
            render(&view, width, height);
            key(&view, Key::Return);
            assert_eq!(bulk.borrow().last(), Some(&expected));
        }
    }
}
