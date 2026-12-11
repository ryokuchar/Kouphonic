//! Real software-window pointer sequences through the production hide boundary.
use super::{MainWindow, run, window_input};
use slint::{ComponentHandle, Model, ModelRc, platform::{PointerEventButton, WindowEvent}};
use slint::private_unstable_api::re_exports::{AccessibleStringProperty as Property, ItemRc, TouchArea, WindowInner};
use std::{cell::{Cell, RefCell}, rc::Rc};
slint::slint! {
    import { Slider } from "std-widgets.slint";
    export component SliderCancelProbe inherits Window {
        width:400px;height:100px;
        in-out property <bool> available:true;
        in-out property <float> amount:40;
        callback edited(float);
        callback released(float);
        Slider {x:20px;y:20px;width:360px;height:28px;enabled:root.available;value<=>root.amount;
            accessible-label:"Probe slider";changed(value)=>{root.edited(value);}released(value)=>{root.released(value);}}
    }
}

fn render(view: &impl ComponentHandle) {
    slint::platform::update_timers_and_animations();
    let _ = view.window().take_snapshot().unwrap();
}
fn fixture() -> MainWindow {
    let view = MainWindow::new().unwrap();
    view.set_ready(true);
    view.set_motion_speed_index(3);
    view.set_can_seek(true);
    view.set_duration(120.);
    view.set_position(20.);
    view.set_gain_percent(40.);
    view.show().unwrap();
    view.window().set_size(slint::LogicalSize::new(1280.,800.));
    view.set_shown_scene(view.get_target_scene());
    render(&view);
    view
}
fn items(root: ItemRc) -> Vec<ItemRc> {
    let mut result=Vec::new(); let mut pending=vec![root];
    while let Some(item)=pending.pop() {
        let mut child=item.first_child();
        while let Some(next)=child {child=next.next_sibling();pending.push(next);}
        result.push(item);
    }
    result
}
fn controls(view: &impl ComponentHandle) -> Vec<ItemRc> {
    items(ItemRc::new_root(WindowInner::from_pub(view.window()).component()))
        .into_iter().filter(|item| item.is_visible() && item.is_accessible()
            && !item.supported_accessibility_actions().is_empty()).collect()
}
fn control(view: &impl ComponentHandle, label: &str) -> ItemRc {
    controls(view).into_iter().find(|item| item.accessible_string_property(Property::Label).as_deref()==Some(label)).unwrap_or_else(||panic!("Missing {label}"))
}
fn rectangle(item: &ItemRc) -> (f32,f32,f32,f32) {
    let geometry=item.geometry(); let point=item.map_to_window(geometry.origin);
    (point.x,point.y,geometry.size.width,geometry.size.height)
}
fn pressed(item: &ItemRc) -> bool {
    items(item.clone()).into_iter().any(|item| item.downcast::<TouchArea>()
        .is_some_and(|area| TouchArea::FIELD_OFFSETS.pressed().apply_pin(area.as_pin_ref()).get()))
}
fn move_pointer(view: &impl ComponentHandle,x:f32,y:f32) {
    view.window().dispatch_event(WindowEvent::PointerMoved {position:slint::LogicalPosition::new(x,y)});
    render(view);
}
fn down(view: &impl ComponentHandle,x:f32,y:f32) {
    move_pointer(view,x,y);
    view.window().dispatch_event(WindowEvent::PointerPressed {position:slint::LogicalPosition::new(x,y),button:PointerEventButton::Left});
    render(view);
}
fn up(view: &impl ComponentHandle,x:f32,y:f32) {
    view.window().dispatch_event(WindowEvent::PointerReleased {position:slint::LogicalPosition::new(x,y),button:PointerEventButton::Left});
    render(view);
}
fn hide_restore(view: &MainWindow) {
    window_input::retire(view);
    view.hide().unwrap();
    view.show().unwrap();
    render(view);
}

#[test]
fn held_dividers_do_not_resume_after_hide_restore_without_a_new_down() {
    run(|| {
        let mut violations=Vec::new();
        for index in 0..3 {
            let view=fixture();
            let dividers=controls(&view).into_iter().filter(|item| item.accessible_string_property(Property::Label)
                .is_some_and(|label|(0..13).any(|key| label.as_str()==view.invoke_divider_label(key).as_str()))
                && rectangle(item).2>0. && rectangle(item).3>0.).collect::<Vec<_>>();
            assert_eq!(dividers.len(),3);
            let divider=&dividers[index];
            let label=divider.accessible_string_property(Property::Label).unwrap();
            let ratios=Rc::new(slint::VecModel::from(view.get_layout_ratios().iter().collect::<Vec<_>>()));
            view.set_layout_ratios(ModelRc::from(ratios.clone()));
            let edits=Rc::new(RefCell::new(Vec::new())); let observed=edits.clone();
            let weak=view.as_weak();
            view.on_ratio_edited(move |key,value| {
                observed.borrow_mut().push((key,value));ratios.set_row_data(key as usize,value);
                let view=weak.upgrade().unwrap();view.set_shown_scene(view.get_target_scene());
            });
            let (x,y,w,h)=rectangle(divider);let start=(x+w/2.,y+h/2.);
            let horizontal=w>h;
            let moved=(start.0+if horizontal {0.} else {35.},start.1+if horizontal {35.} else {0.});
            down(&view,start.0,start.1);
            assert!(pressed(divider) && view.get_divider_dragging(),"real divider Down: {label}");
            move_pointer(&view,moved.0,moved.1);
            assert!(!edits.borrow().is_empty(),"real divider Move: {label}");
            let before=edits.borrow().clone();
            hide_restore(&view);
            let retained_press=pressed(divider);
            let tail=(moved.0+if horizontal {0.} else {30.},moved.1+if horizontal {30.} else {0.});
            move_pointer(&view,tail.0,tail.1);up(&view,tail.0,tail.1);
            eprintln!("DIVIDER_POINTER {label}: before={before:?}, after={:?}, pressed-after-hide={retained_press}",edits.borrow());
            if retained_press || *edits.borrow()!=before {violations.push(label.clone());}
            assert!(!view.get_divider_dragging());
            // A newly pressed gesture must still work on the owner's current geometry.
            let (x,y,w,h)=rectangle(divider);let start=(x+w/2.,y+h/2.);let count=edits.borrow().len();
            down(&view,start.0,start.1);
            move_pointer(&view,start.0+if horizontal {0.} else {15.},start.1+if horizontal {15.} else {0.});
            up(&view,start.0+if horizontal {0.} else {15.},start.1+if horizontal {15.} else {0.});
            assert!(edits.borrow().len()>count,"new Down retains divider editing: {label}");
            view.hide().unwrap();
        }
        assert!(violations.is_empty(),"retained divider owners: {violations:?}");
    });
}

fn slider_case(seek:bool,disable_before_hide:bool) {
    let view=fixture();
    let label=if seek {"Seek position in seconds"} else {"Application volume percent"};
    let slider=control(&view,label);
    let begins=Rc::new(Cell::new(0));let sink=begins.clone();view.on_begin_seek(move||sink.set(sink.get()+1));
    let seeks=Rc::new(RefCell::new(Vec::new()));let sink=seeks.clone();view.on_seek(move|value|sink.borrow_mut().push(value));
    let gains=Rc::new(RefCell::new(Vec::new()));let sink=gains.clone();let weak=view.as_weak();
    view.on_gain(move|value|{sink.borrow_mut().push(value);weak.upgrade().unwrap().set_gain_percent(value);});
    let (x,y,w,h)=rectangle(&slider);let start=(x+w*0.35,y+h/2.);let moved=(x+w*0.55,y+h/2.);
    down(&view,start.0,start.1);move_pointer(&view,moved.0,moved.1);
    assert!(pressed(&slider),"real slider Down: {label}");
    if seek {assert!(view.get_seek_editing() && begins.get()>0);} else {assert!(!gains.borrow().is_empty());}
    if disable_before_hide {if seek {view.set_can_seek(false);}else{view.set_ready(false);}render(&view);}
    hide_restore(&view);
    let retained_press=pressed(&slider);
    if disable_before_hide {if seek {view.set_can_seek(true);}else{view.set_ready(true);}render(&view);}
    let position=view.get_position();let volume=view.get_gain_percent();let before_gains=gains.borrow().clone();
    let before_seeks=seeks.borrow().clone();let before_begins=begins.get();
    let tail=(x+w*0.75,y+h/2.);move_pointer(&view,tail.0,tail.1);up(&view,tail.0,tail.1);
    let valid=!retained_press && *gains.borrow()==before_gains && *seeks.borrow()==before_seeks
        && begins.get()==before_begins && view.get_position()==position && view.get_gain_percent()==volume;
    eprintln!("SLIDER_POINTER {label} disabled={disable_before_hide}: pressed-after-hide={retained_press}, seeks-before={before_seeks:?}, seeks-after={:?}, gains-before={before_gains:?}, gains-after={:?}",seeks.borrow(),gains.borrow());
    let seek_count=seeks.borrow().len();let gain_count=gains.borrow().len();
    down(&view,start.0,start.1);move_pointer(&view,moved.0,moved.1);up(&view,moved.0,moved.1);
    if seek {assert_eq!(seeks.borrow().len(),seek_count+1,"fresh seek commits once");}
    else {assert!(gains.borrow().len()>gain_count,"fresh volume edit works");}
    view.hide().unwrap();
    assert!(valid,"slider owner resumed without a fresh Down: {label}, disabled={disable_before_hide}");
}
#[test]
fn held_seek_slider_does_not_resume_or_commit_after_hide_restore() {run(||slider_case(true,false));}
#[test]
fn held_volume_slider_does_not_resume_after_hide_restore() {run(||slider_case(false,false));}
#[test]
fn disabled_seek_pointer_owner_retires_before_reenable() {run(||slider_case(true,true));}
#[test]
fn disabled_volume_pointer_owner_retires_before_reenable() {run(||slider_case(false,true));}

#[test]
fn volume_wheel_uses_slider_bounds_and_availability() {
    run(|| {
        let view = fixture();
        let slider = control(&view, "Application volume percent");
        let (x, y, width, height) = rectangle(&slider);
        let center = x + width / 2.;
        let wheel = |pointer_x, delta_x, delta_y| {
            view.window().dispatch_event(WindowEvent::PointerScrolled {
                position: slint::LogicalPosition::new(pointer_x, y + height / 2.),
                delta_x,
                delta_y,
            });
        };
        let gains = Rc::new(RefCell::new(Vec::new()));
        let sink = gains.clone();
        let weak = view.as_weak();
        view.on_gain(move |value| {
            sink.borrow_mut().push(value);
            weak.upgrade().unwrap().set_gain_percent(value);
        });

        wheel(center, 0., 60.);
        wheel(center, 0., 60.);
        wheel(center, 0., -60.);
        wheel(center, 60., 0.);
        wheel(x + width + 4., 0., 60.);
        assert_eq!(*gains.borrow(), [41., 42., 41.]);
        assert_eq!(view.get_dock_volume_value(), 41.);

        view.set_gain_percent(99.5);
        wheel(center, 0., 60.);
        wheel(center, 0., 60.);
        view.set_gain_percent(0.5);
        wheel(center, 0., -60.);
        wheel(center, 0., -60.);
        assert_eq!(*gains.borrow(), [41., 42., 41., 100., 0.]);

        view.set_application_muted(true);
        wheel(center, 0., 60.);
        view.set_application_muted(false);
        view.set_search_settings_open(true);
        wheel(center, 0., 60.);
        assert_eq!(*gains.borrow(), [41., 42., 41., 100., 0.]);
        view.hide().unwrap();
    });
}

#[test]
fn toolkit_pointer_cancel_clears_slider_release_owner_even_while_disabled() {
    run(|| {
        let mut violations=Vec::new();
        for disabled in [false,true] {
            let view=SliderCancelProbe::new().unwrap();view.show().unwrap();
            view.window().set_size(slint::LogicalSize::new(400.,100.));render(&view);
            let slider=control(&view,"Probe slider");
            let edits=Rc::new(RefCell::new(Vec::new()));let sink=edits.clone();view.on_edited(move|value|sink.borrow_mut().push(value));
            let releases=Rc::new(RefCell::new(Vec::new()));let sink=releases.clone();view.on_released(move|value|sink.borrow_mut().push(value));
            down(&view,140.,34.);move_pointer(&view,200.,34.);assert!(pressed(&slider));
            if disabled {view.set_available(false);render(&view);}
            // Same documented teardown event dispatched by the production hide boundary.
            view.window().dispatch_event(WindowEvent::PointerExited);
            view.hide().unwrap();view.show().unwrap();render(&view);
            let retained_press=pressed(&slider);view.set_available(true);render(&view);
            let before=edits.borrow().clone();move_pointer(&view,280.,34.);up(&view,280.,34.);
            eprintln!("SLIDER_CANCEL disabled={disabled}: pressed-after-exit={retained_press}, releases={:?}, before={before:?}, after={:?}",releases.borrow(),edits.borrow());
            if retained_press || !releases.borrow().is_empty() || *edits.borrow()!=before {violations.push(disabled);}
            let released=releases.borrow().len();down(&view,140.,34.);move_pointer(&view,200.,34.);up(&view,200.,34.);
            assert_eq!(releases.borrow().len(),released+1,"a fresh gesture still releases once");
            let before=view.get_amount();let released=releases.borrow().len();
            let text=slint::SharedString::from(slint::platform::Key::RightArrow);
            view.window().dispatch_event(WindowEvent::KeyPressed {text:text.clone()});
            view.window().dispatch_event(WindowEvent::KeyReleased {text});render(&view);
            assert_eq!(view.get_amount(),before+1.,"keyboard editing survives pointer retirement");
            assert_eq!(releases.borrow().len(),released+1,"keyboard release retains its original commit path");
            view.hide().unwrap();
        }
        assert!(violations.is_empty(),"cancelled slider owner survived: disabled={violations:?}");
    });
}
