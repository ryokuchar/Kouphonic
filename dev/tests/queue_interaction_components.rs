// GPL-3.0-only. Generated Queue widgets on the software adapter; no playback.
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};
slint::slint! {
    import {QueuePanel} from "../../src/queue_panel.slint";
    import {QueueTrackRow} from "../../src/queue_types.slint";
    export component QueueInputHarness inherits Window{
        preferred-width:480px;preferred-height:320px;min-width:0px;min-height:0px;max-width:20000px;max-height:20000px;
        in property<[QueueTrackRow]> rows;
        in-out property<bool> motion;
        out property<float> scroll:panel.scroll-y/1px;
        out property<float> unit:panel.row-height/1px;
        out property<float> body-top:panel.rows-y/1px;
        out property<float> viewport:panel.viewport-height/1px;
        out property<float> viewport-width:panel.viewport-width/1px;
        out property<float> content:panel.content-height/1px;
        out property<int> realized:panel.realized-rows;
        out property<bool> rows-focused:panel.rows-focused;
        callback begin(string)->string;callback consume(string,string)->bool;callback cancel(string);callback activity;callback finished(string);
        public function follow(key:string,offset:float){panel.reveal-follow(key,offset*1px);}
        public function focus-rows(){panel.focus-rows();}
        panel:=QueuePanel{width:parent.width;height:parent.height;rows:root.rows;selected-name:"Generated Queue";has-current:true;motion-allowed:root.motion;motion-speed:1;
            member-begin(token)=>{return root.begin(token);}member-consume(key,token)=>{return root.consume(key,token);}member-cancel(key)=>{root.cancel(key);}manual-activity=>{root.activity();}follow-finished(key)=>{root.finished(key);}
        }
    }
}
fn setup() -> QueueInputHarness {
    let initialize = crate::ui::tests::isolated_component();
    drop(initialize);
    let view = QueueInputHarness::new().unwrap();
    view.window().set_size(slint::PhysicalSize::new(480, 320));
    view.show().unwrap();
    view
}
fn setup_clock() -> (QueueInputHarness, Rc<Cell<Duration>>) {
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
    struct Platform(Rc<Cell<Duration>>);
    impl slint::platform::Platform for Platform {
        fn create_window_adapter(&self) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
            Ok(MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer))
        }
        fn duration_since_start(&self) -> Duration { self.0.get() }
    }
    let clock = Rc::new(Cell::new(Duration::ZERO));
    slint::platform::set_platform(Box::new(Platform(clock.clone()))).unwrap();
    let view = QueueInputHarness::new().unwrap();
    view.window().set_size(slint::PhysicalSize::new(480, 320));
    view.show().unwrap();
    (view, clock)
}
fn render(view: &QueueInputHarness) {
    slint::platform::update_timers_and_animations();
    view.window().take_snapshot().unwrap();
}
struct LazyRows {
    reads: Cell<usize>,
    notify: slint::ModelNotify,
}
#[test]
fn queue_repair_wheel_completes_travel_and_captured_burst_after_follow_interrupt() {
    // Public PointerScrolled injects Cancelled: this preserves the immediate
    // wheel/burst/owned-follow control alongside the separate animated Moved case.
    use slint::platform::WindowEvent;
    let (view, clock) = setup_clock();
    view.set_rows(ModelRc::from(Rc::new(LazyRows { reads: Cell::new(0), notify: Default::default() })));
    view.set_motion(true);
    render(&view);
    let activity = Rc::new(Cell::new(0));
    let observed = activity.clone();
    view.on_activity(move || observed.set(observed.get() + 1));
    let point = slint::LogicalPosition::new(100., view.get_body_top() + 40.);
    view.window().dispatch_event(WindowEvent::PointerScrolled {position:point,delta_x:0.,delta_y:-160.});
    render(&view);
    clock.set(Duration::from_millis(230));
    render(&view);
    assert!((view.get_scroll() + 160.).abs() < 1., "Public wheel must complete its full delta, got {}", view.get_scroll());
    let old_activity = activity.get();
    // Same-position burst remains inside the ancestor Flickable capture window.
    view.window().dispatch_event(WindowEvent::PointerScrolled {position:point,delta_x:0.,delta_y:-80.});
    render(&view);
    clock.set(Duration::from_millis(460));
    render(&view);
    assert!((view.get_scroll() + 240.).abs() < 1., "Captured wheel burst must travel, got {}", view.get_scroll());
    assert!(activity.get() > old_activity);
    let finished = Rc::new(RefCell::new(Vec::new()));
    let observed = finished.clone();
    view.on_finished(move |key| observed.borrow_mut().push(key.to_string()));
    view.invoke_follow("retiring-follow".into(), -800.);
    render(&view);
    clock.set(Duration::from_millis(490));
    render(&view);
    let interrupted = view.get_scroll();
    view.window().dispatch_event(WindowEvent::PointerScrolled {position:point,delta_x:0.,delta_y:-100.});
    render(&view);
    clock.set(Duration::from_millis(740));
    render(&view);
    assert!((view.get_scroll() - (interrupted - 100.)).abs() < 3., "Wheel must replace follow and finish: start={interrupted}, final={}",view.get_scroll());
    assert!(finished.borrow().is_empty(), "Retired reveal must never complete");
    view.hide().unwrap();
}

#[test]
fn queue_moved_phase_preserves_animation_and_full_travel() {
    use i_slint_core::input::{BackendMouseEvent, TouchPhase};
    use i_slint_core::lengths::logical_point_from_api;
    use slint::platform::{Key, WindowEvent};

    let (view, clock) = setup_clock();
    let rows = (0..263)
        .map(|rank| QueueTrackRow {
            token: format!("generated-{rank}").into(),
            title: format!("Generated row {rank:04}").into(),
            relative_number: (rank - 260).to_string().into(),
            current: rank == 260,
        })
        .collect::<Vec<_>>();
    view.set_rows(ModelRc::from(Rc::new(VecModel::from(rows))));
    view.set_motion(true);
    let activity = Rc::new(Cell::new(0u32));
    let observed = activity.clone();
    view.on_activity(move || observed.set(observed.get() + 1));
    render(&view);
    view.invoke_focus_rows();
    view.window().dispatch_event(WindowEvent::KeyPressed { text: Key::End.into() });
    view.window().dispatch_event(WindowEvent::KeyReleased { text: Key::End.into() });
    clock.set(Duration::from_millis(1000));
    render(&view);

    let start = view.get_scroll();
    let viewport = view.get_viewport();
    let width = view.get_viewport_width();
    let content = view.get_content();
    assert!(width > 0. && viewport > 0. && content > viewport * 2. && start < -120.,
        "Measured overflow and inward wheel room required: y={start}, viewport={viewport}, content={content}");
    assert!((start - (viewport - content)).abs() < 1., "Key End must establish the measured tail");
    let point = slint::LogicalPosition::new(width / 2., view.get_body_top() + viewport / 2.);
    view.window().dispatch_event(WindowEvent::PointerMoved { position: point });
    let before_activity = activity.get();
    // Preserve native backend phase: public PointerScrolled would turn this
    // into Cancelled and bypass the physics-before-scrolled ordering regression.
    view.window().dispatch_event(WindowEvent::internal(BackendMouseEvent::Wheel {
        position: logical_point_from_api(point),
        delta_x: 0.,
        delta_y: 120.,
        phase: TouchPhase::Moved,
    }));
    render(&view);
    let mut samples = vec![(0u64, view.get_scroll())];
    for elapsed in [16u64, 90, 230] {
        clock.set(Duration::from_millis(1000 + elapsed));
        render(&view);
        samples.push((elapsed, view.get_scroll()));
    }
    let target = (start + 120.).min(0.);
    let intermediate = samples[1].1 > start + 0.05 && samples[1].1 < target - 0.05
        && samples[2].1 > samples[1].1 && samples[2].1 < target - 0.05;
    let settled = (samples[3].1 - target).abs() < 1.;
    let activity_delta = activity.get() - before_activity;
    let sample_json = samples.iter().map(|(t, y)| format!("[{t},{y}]")).collect::<Vec<_>>().join(",");
    println!("MOVED_INTEGRATED_RESULT {{\"phase\":\"Moved\",\"delta_y\":120,\"point\":[{},{}],\"start\":{},\"viewport\":{},\"content\":{},\"target\":{},\"activity_delta\":{},\"samples\":[{}],\"intermediate\":{},\"settled\":{}}}",
        point.x, point.y, start, viewport, content, target, activity_delta, sample_json, intermediate, settled);
    view.hide().unwrap();
    assert!(activity_delta > 0, "Original manual activity must receive the Moved wheel");
    assert!(intermediate && settled,
        "Moved must preserve intermediate physics and full travel: start={start}, target={target}, samples={samples:?}");
}
impl Model for LazyRows {
    type Data = QueueTrackRow;
    fn row_count(&self) -> usize {
        4096
    }
    fn row_data(&self, index: usize) -> Option<Self::Data> {
        self.reads.set(self.reads.get() + 1);
        (index < 4096).then(|| QueueTrackRow {
            token: format!("queue-token:{index}").into(),
            title: format!("Generated {index}").into(),
            relative_number: index.to_string().into(),
            current: index == 0,
        })
    }
    fn model_tracker(&self) -> &dyn slint::ModelTracker {
        &self.notify
    }
}
#[test]
fn interaction_queue_component_clamped_wheel_virtual_rows_and_programmatic_reveal() {
    use slint::platform::WindowEvent;
    let view = setup();
    let rows = Rc::new(LazyRows {
        reads: Cell::new(0),
        notify: Default::default(),
    });
    view.set_rows(ModelRc::from(rows.clone()));
    let manual = Rc::new(Cell::new(0));
    let seen = manual.clone();
    view.on_activity(move || seen.set(seen.get() + 1));
    let finished = Rc::new(RefCell::new(Vec::new()));
    let seen = finished.clone();
    view.on_finished(move |key| seen.borrow_mut().push(key.to_string()));
    render(&view);
    assert!(view.get_realized() as f32 <= ((view.get_viewport() / view.get_unit()).ceil() + 2.));
    assert!(
        rows.reads.get() < 4096,
        "Virtual presentation must not scan every Queue row"
    );
    let position = slint::LogicalPosition::new(100., view.get_body_top() + 40.);
    view.window().dispatch_event(WindowEvent::PointerScrolled {
        position,
        delta_x: 0.,
        delta_y: 96.,
    });
    render(&view);
    assert_eq!(view.get_scroll(), 0.);
    assert!(manual.get() > 0, "Clamped Wheel is still manual activity");
    view.window().dispatch_event(WindowEvent::PointerScrolled {
        position,
        delta_x: 0.,
        delta_y: -160.,
    });
    render(&view);
    assert!(view.get_scroll() < 0.);
    let before = manual.get();
    view.invoke_focus_rows();
    view.invoke_follow("exact-reveal".into(), -400.);
    render(&view);
    render(&view);
    assert_eq!(view.get_scroll(), -400.);
    assert_eq!(
        manual.get(),
        before,
        "Programmatic reveal is not user activity"
    );
    assert_eq!(&*finished.borrow(), &["exact-reveal"]);
    assert!(view.get_rows_focused());
    view.set_motion(true);
    view.invoke_follow("finite-reveal".into(), -800.);
    render(&view);
    std::thread::sleep(Duration::from_millis(40));
    render(&view);
    assert!(view.get_scroll() <= -400. && view.get_scroll() > -800.);
    std::thread::sleep(Duration::from_millis(230));
    render(&view);
    render(&view);
    assert_eq!(view.get_scroll(), -800.);
    assert_eq!(manual.get(), before);
    assert_eq!(finished.borrow().len(), 2);
    assert!(view.get_rows_focused());
    view.hide().unwrap();
}
#[test]
fn interaction_queue_component_label_rebase_keeps_press_and_geometry_cancels() {
    use slint::platform::{PointerEventButton, WindowEvent};
    let view = setup();
    let rows = Rc::new(VecModel::from(
        (0..3)
            .map(|i| QueueTrackRow {
                token: format!("opaque-{i}").into(),
                title: format!("Generated {i}").into(),
                relative_number: i.to_string().into(),
                current: false,
            })
            .collect::<Vec<_>>(),
    ));
    view.set_rows(ModelRc::from(rows.clone()));
    let issued = Rc::new(Cell::new(0));
    let serial = issued.clone();
    view.on_begin(move |_| {
        serial.set(serial.get() + 1);
        format!("down:{}", serial.get()).into()
    });
    let consumed = Rc::new(RefCell::new(Vec::new()));
    let seen = consumed.clone();
    view.on_consume(move |key, token| {
        seen.borrow_mut().push((key.to_string(), token.to_string()));
        true
    });
    let canceled = Rc::new(RefCell::new(Vec::new()));
    let seen = canceled.clone();
    view.on_cancel(move |key| seen.borrow_mut().push(key.to_string()));
    render(&view);
    let point = slint::LogicalPosition::new(100., view.get_body_top() + view.get_unit() / 2.);
    view.window().dispatch_event(WindowEvent::PointerPressed {
        position: point,
        button: PointerEventButton::Left,
    });
    let mut row = rows.row_data(0).unwrap();
    row.relative_number = "0".into();
    row.current = true;
    rows.set_row_data(0, row);
    render(&view);
    view.window().dispatch_event(WindowEvent::PointerReleased {
        position: point,
        button: PointerEventButton::Left,
    });
    assert_eq!(&*consumed.borrow(), &[("down:1".into(), "opaque-0".into())]);
    view.window().dispatch_event(WindowEvent::PointerPressed {
        position: point,
        button: PointerEventButton::Left,
    });
    view.window().set_size(slint::PhysicalSize::new(530, 320));
    render(&view);
    view.window().dispatch_event(WindowEvent::PointerReleased {
        position: point,
        button: PointerEventButton::Left,
    });
    assert_eq!(consumed.borrow().len(), 1);
    assert!(canceled.borrow().iter().any(|k| k == "down:2"));
    view.hide().unwrap();
}
