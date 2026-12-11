//! GPL-3.0-only. Same embedded Fluent/global and actual first-party primitive.
//! Software-rendered visual/input/AX proof; no native window or endpoint.
use slint::ComponentHandle;
use std::rc::Rc;
thread_local! { static PROBE_CLOCK: std::cell::Cell<std::time::Duration> = const { std::cell::Cell::new(std::time::Duration::ZERO) }; }
slint::slint! {
    import { Button, CheckBox, LineEdit, SpinBox, TextEdit, Slider, ComboBox, Palette, FocusPolicy as StandardPolicy } from "std-widgets.slint";
    export { Palette } from "std-widgets.slint";
    import { FocusPolicy as ApplicationPolicy } from "../../src/focus_policy.slint";
    import { AdaptiveButton } from "../../src/adaptive_button.slint";
    export component FocusPolicyProbe inherits Window {
        width:700px;height:500px;background:#212021;default-font-family:"Segoe UI";default-font-size:14px;
        out property <bool> standard-policy:StandardPolicy.keyboard-focus-visible;
        out property <bool> application-policy:ApplicationPolicy.keyboard-focus-visible;
        out property <int> focus-mask:(button.has-focus?1:0)+(check.has-focus?2:0)+(edit.has-focus?4:0)+(custom.has-focus?8:0)+(number.has-focus?16:0)+(text.has-focus?32:0)+(slider.has-focus?64:0)+(combo.has-focus?128:0);
        out property <bool> checked:check.checked;
        out property <string> edit-text:edit.text;
        out property <int> number-value:number.value;
        out property <float> slider-value:slider.value;
        out property <string> text-value:text.text;
        out property <int> combo-index:combo.current-index;
        in-out property <int> activations;
        in-out property <int> accepts;
        in-out property <bool> controls-enabled:true;
        public function app-policy(value:bool) {ApplicationPolicy.keyboard-focus-visible=value;}
        public function std-policy(value:bool) {StandardPolicy.keyboard-focus-visible=value;}
        public function open-policy-popup() {policy-popup.show();}
        public function close-policy-popup() {policy-popup.close();}
        public function focus-target(target:int) {if target==0 {button.focus();}else if target==1 {check.focus();}else if target==2 {edit.focus();}else if target==3 {custom.focus();}else if target==4 {number.focus();}else if target==5 {text.focus();}else if target==6 {slider.focus();}else {combo.focus();}}
        button:=Button{x:20px;y:20px;width:200px;height:40px;text:"Standard button";enabled:root.controls-enabled;clicked=>{root.activations+=1;}}
        check:=CheckBox{x:20px;y:80px;width:200px;height:40px;text:"Standard check";checked:true;enabled:root.controls-enabled;}
        edit:=LineEdit{x:20px;y:140px;width:260px;height:40px;text:"seed";accessible-label:"Editable control";enabled:root.controls-enabled;accepted=>{root.accepts+=1;}}
        custom:=AdaptiveButton{x:350px;y:20px;width:200px;height:40px;label:"Actual custom control";enabled:root.controls-enabled;clicked=>{root.activations+=1;}}
        number:=SpinBox{x:20px;y:200px;width:260px;height:40px;value:7;minimum:0;maximum:20;accessible-label:"Editable number";enabled:root.controls-enabled;}
        text:=TextEdit{x:20px;y:260px;width:260px;height:80px;text:"text edit";accessible-label:"Editable text area";enabled:root.controls-enabled;}
        slider:=Slider{x:20px;y:360px;width:260px;height:40px;value:5;minimum:0;maximum:10;accessible-label:"Actual slider";enabled:root.controls-enabled;}
        combo:=ComboBox{x:20px;y:420px;width:260px;height:40px;model:["First","Second"];current-index:0;accessible-label:"Actual combo";enabled:root.controls-enabled;}
        policy-popup:=PopupWindow {
            x:350px;y:200px;width:260px;height:120px;
            Rectangle {background:#212021;}
            forward-focus:popup-standard;
            popup-standard:=Button{x:10px;y:10px;width:240px;height:40px;text:"Standard inside popup";}
            AdaptiveButton{x:10px;y:65px;width:240px;height:40px;label:"Custom inside popup";}
        }
    }
}
fn setup()->FocusPolicyProbe {
    use slint::platform::software_renderer::{MinimalSoftwareWindow,RepaintBufferType};
    struct Platform(Rc<MinimalSoftwareWindow>);
    impl slint::platform::Platform for Platform {
        fn create_window_adapter(&self)->Result<Rc<dyn slint::platform::WindowAdapter>,slint::PlatformError>{Ok(self.0.clone())}
        fn duration_since_start(&self)->std::time::Duration {PROBE_CLOCK.with(|clock|clock.get())}
    }
    slint::platform::set_platform(Box::new(Platform(MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer)))).unwrap();
    let view=FocusPolicyProbe::new().unwrap();view.global::<Palette>().set_color_scheme(slint::language::ColorScheme::Dark);
    view.show().unwrap();view.window().set_size(slint::LogicalSize::new(700.,500.));view
}
fn snapshot(view:&FocusPolicyProbe)->slint::SharedPixelBuffer<slint::Rgba8Pixel> {
    PROBE_CLOCK.with(|clock|clock.set(clock.get()+std::time::Duration::from_millis(250)));
    slint::platform::update_timers_and_animations();let _=view.window().take_snapshot().unwrap();
    PROBE_CLOCK.with(|clock|clock.set(clock.get()+std::time::Duration::from_millis(250)));
    slint::platform::update_timers_and_animations();view.window().take_snapshot().unwrap()
}
fn ax(view:&FocusPolicyProbe)->Vec<(String,String,String,String,String)> {
    use slint::private_unstable_api::re_exports::{AccessibleStringProperty as P,ItemRc,WindowInner};
    let mut stack=vec![ItemRc::new_root(WindowInner::from_pub(view.window()).component())];let mut out=Vec::new();
    while let Some(item)=stack.pop() {
        if item.is_visible() && item.is_accessible() {
            let get=|p|item.accessible_string_property(p).map(|s|s.to_string()).unwrap_or_default();
            out.push((get(P::Label),get(P::DelegateFocus),get(P::Enabled),get(P::Checked),get(P::Value)));
        }
        let mut child=item.first_child();while let Some(item)=child {child=item.next_sibling();stack.push(item);}
    }
    out.sort();out
}
fn key(view:&FocusPolicyProbe,text:impl Into<slint::SharedString>) {
    use slint::platform::WindowEvent;let text=text.into();
    view.window().dispatch_event(WindowEvent::KeyPressed{text:text.clone()});view.window().dispatch_event(WindowEvent::KeyReleased{text});
}
fn ax_item(view:&FocusPolicyProbe,label:&str)->slint::private_unstable_api::re_exports::ItemRc {
    use slint::private_unstable_api::re_exports::{ItemRc,WindowInner};
    ax_item_below(ItemRc::new_root(WindowInner::from_pub(view.window()).component()),label)
}
fn ax_item_below(root:slint::private_unstable_api::re_exports::ItemRc,label:&str)->slint::private_unstable_api::re_exports::ItemRc {
    use slint::private_unstable_api::re_exports::AccessibleStringProperty as P;
    let mut stack=vec![root];
    while let Some(item)=stack.pop() {
        if item.is_visible() && item.is_accessible() && item.accessible_string_property(P::Label).is_some_and(|value|value==label) {return item;}
        let mut child=item.first_child();while let Some(item)=child {child=item.next_sibling();stack.push(item);}
    }
    panic!("Missing actual AX control {label}")
}
fn focus_scope_below(root:slint::private_unstable_api::re_exports::ItemRc)->slint::private_unstable_api::re_exports::ItemRc {
    use slint::private_unstable_api::re_exports::FocusScope;
    let mut stack=vec![root];
    while let Some(item)=stack.pop() {
        if item.clone().downcast::<FocusScope>().is_some(){return item;}
        let mut child=item.first_child();while let Some(item)=child {child=item.next_sibling();stack.push(item);}
    }
    panic!("Missing real standard control focus scope")
}
#[test]
fn canonical_policy_reaches_standard_and_actual_custom_pixels_preserving_focus_ax_and_editing() {
    let view=setup();assert!(view.get_standard_policy() && view.get_application_policy());
    let rects=[(20,20,200,40),(20,80,200,40),(20,140,260,40),(350,20,200,40),(20,200,260,40),(20,260,260,80),(20,360,260,40),(20,420,260,40)];
    for (target,(x,y,w,h)) in rects.into_iter().enumerate() {
        view.invoke_std_policy(true);view.invoke_focus_target(target as i32);
        let visible=snapshot(&view);let mask=view.get_focus_mask();let before_ax=ax(&view);
        assert_eq!(mask,1<<target,"Actual logical focus for target {target}");
        view.invoke_app_policy(false);assert!(!view.get_standard_policy());let hidden=snapshot(&view);
        assert_eq!(view.get_focus_mask(),mask);assert_eq!(ax(&view),before_ax,"Visual gate changed AX properties for {target}");
        let changed=(y..y+h).flat_map(|py|(x..x+w).map(move|px|(px,py))).filter(|(px,py)|(!(target==2 || target==4 || target==5) || *py>=y+h-4) && visible.as_slice()[py*700+px]!=hidden.as_slice()[py*700+px]).count();
        assert!(changed>10,"No actual focus-decoration pixels gated for {target}: {changed}");
        view.invoke_std_policy(true);assert!(view.get_application_policy());let restored=snapshot(&view);
        let equal=(y..y+h).flat_map(|py|(x..x+w).map(move|px|(px,py))).filter(|(px,py)|(!(target==2 || target==4 || target==5) || *py>=y+h-4) && visible.as_slice()[py*700+px]!=restored.as_slice()[py*700+px]).count();
        assert_eq!(equal,0,"Restoring policy must restore same control pixels without refocusing: {target}");
        view.invoke_app_policy(false);let _=snapshot(&view);assert_eq!(view.get_focus_mask(),mask);
        assert!(view.get_checked());assert_eq!(view.get_edit_text(),"seed");assert_eq!(view.get_number_value(),7);assert_eq!(view.get_slider_value(),5.);assert_eq!(view.get_text_value(),"text edit");assert_eq!(view.get_combo_index(),0);
        println!("FOCUS_POLICY target={target} changed_pixels={changed} raw_focus_mask={mask} ax=unchanged values=unchanged canonical_aliases=shared");
    }
    // Programmatic/AX focus and genuine editing keep working with decoration hidden.
    view.invoke_app_policy(false);view.invoke_focus_target(2);key(&view,"音");assert!(view.get_edit_text().contains('音'));key(&view,slint::platform::Key::Return);assert_eq!(view.get_accepts(),1);assert!(!view.get_application_policy());
    view.invoke_focus_target(3);key(&view,slint::platform::Key::Space);assert_eq!(view.get_activations(),1);assert_eq!(view.get_focus_mask(),8);assert!(!view.get_standard_policy());
    view.invoke_focus_target(1);key(&view,slint::platform::Key::Space);assert!(!view.get_checked());assert!(!view.get_application_policy());
    view.invoke_focus_target(4);key(&view,slint::platform::Key::UpArrow);assert_eq!(view.get_number_value(),8);
    view.invoke_focus_target(6);key(&view,slint::platform::Key::RightArrow);assert!(view.get_slider_value()>5.);
    // The real Fluent popup keeps raw focus/selection. Its list covers the
    // parent border and has semantic selection, with no focus-stroke of its own.
    // AX Expand and Default do not imply a key event.
    use slint::private_unstable_api::re_exports::{AccessibilityAction as A,AccessibleStringProperty as P,WindowInner};
    view.invoke_focus_target(7);let combo=ax_item(&view,"Actual combo");combo.accessible_action(&A::Expand);
    let hidden=snapshot(&view);assert_eq!(WindowInner::from_pub(view.window()).active_popups().len(),1);
    assert_eq!(combo.accessible_string_property(P::Expanded).as_deref(),Some("true"));
    assert!(!view.get_standard_policy());assert_eq!(view.get_focus_mask(),128);
    let before_ax=ax(&view);view.invoke_std_policy(true);let visible=snapshot(&view);
    assert!(view.get_application_policy());assert_eq!(view.get_focus_mask(),128);assert_eq!(ax(&view),before_ax);
    assert_eq!(WindowInner::from_pub(view.window()).active_popups().len(),1);
    assert_eq!(hidden.as_slice(),visible.as_slice(),"Actual ComboBox list selection must survive policy changes");
    view.invoke_app_policy(false);let restored=snapshot(&view);assert_eq!(hidden.as_slice(),restored.as_slice());
    key(&view,slint::platform::Key::DownArrow);assert_eq!(view.get_combo_index(),1);assert!(!view.get_application_policy());
    key(&view,slint::platform::Key::Return);let _=snapshot(&view);assert!(WindowInner::from_pub(view.window()).active_popups().is_empty());
    assert_eq!(view.get_focus_mask(),128);assert!(!view.get_standard_policy());
    let before=view.get_activations();ax_item(&view,"Standard button").accessible_action(&A::Default);
    assert_eq!(view.get_activations(),before+1);assert!(!view.get_application_policy());
    println!("FOCUS_POLICY popup=actual-fluent-combo expanded=preserved raw_focus=preserved selection=keyboard-operable ax_actions=no-invented-modality native_delivery=unverified");
    // A standard control constructed inside a real PopupWindow reads the same
    // canonical global while retaining its own raw focus, without re-show/focus.
    view.invoke_open_policy_popup();let _=snapshot(&view);
    let popup_root=slint::private_unstable_api::re_exports::ItemRc::new_root(WindowInner::from_pub(view.window()).active_popups()[0].component.clone());
    let popup_scope=focus_scope_below(ax_item_below(popup_root,"Standard inside popup"));
    WindowInner::from_pub(view.window()).set_focus_item(&popup_scope,true,slint::private_unstable_api::re_exports::FocusReason::Programmatic);
    let focused=||popup_scope.clone().downcast::<slint::private_unstable_api::re_exports::FocusScope>().unwrap().as_pin_ref().has_focus();
    let hidden=snapshot(&view);assert!(focused());
    assert_eq!(WindowInner::from_pub(view.window()).active_popups().len(),1);
    view.invoke_std_policy(true);let visible=snapshot(&view);assert!(focused());
    assert!(hidden.as_slice()!=visible.as_slice(),"Standard popup control must read canonical root policy");
    view.invoke_app_policy(false);let restored=snapshot(&view);assert!(focused());
    assert_eq!(hidden.as_slice(),restored.as_slice());view.invoke_close_policy_popup();let _=snapshot(&view);
    assert!(WindowInner::from_pub(view.window()).active_popups().is_empty());assert!(!view.get_standard_policy());
    println!("FOCUS_POLICY popup=actual-standard-button canonical_root_global=shared raw_focus=preserved pixels=hide-show-hide");
    view.invoke_focus_target(0);view.set_controls_enabled(false);let _=snapshot(&view);view.invoke_std_policy(true);let before=snapshot(&view);view.invoke_app_policy(false);let after=snapshot(&view);assert_eq!(before.as_slice(),after.as_slice(),"Disabled controls must not acquire focus decoration from policy");
    view.hide().unwrap();
}
