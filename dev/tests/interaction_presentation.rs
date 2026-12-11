// GPL-3.0-only. Actual software components; no SQL, desktop or audio owner.
use slint::{ComponentHandle, ModelRc, VecModel};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};
slint::slint! {
    import { DestinationPicker, DestinationPickerRow, DestinationKind } from "../../src/destination_picker.slint";
    import { CardRect } from "../../src/workspace.slint";
    export component PickerHarness inherits Window {
        preferred-width:1000px;preferred-height:700px;min-width:0px;min-height:0px;max-width:10000px;max-height:10000px;
        default-font-family:"Segoe UI";default-font-size:14px;
        in-out property <bool> shown:true;in-out property <bool> pending;
        in-out property <string> session:"source-1";
        in-out property <string> revision:"dest-1";
        in property <[DestinationPickerRow]> playlists;in property <[DestinationPickerRow]> queues;
        in-out property <string> playlist-name:"Playlist 世界";in-out property <string> queue-name:"Queue 世界";
        in-out property <bool> can-playlist:true;in-out property <bool> can-queue:true;
        out property <CardRect> left:picker.playlist-column-rect;out property <CardRect> right:picker.queue-column-rect;
        out property <CardRect> left-create:picker.playlist-creation;out property <CardRect> right-create:picker.queue-creation;
        out property <float> offset:picker.horizontal-offset;
        callback issue(string)->string;callback added(string,DestinationKind,string,string,string);callback created(string,DestinationKind,string,string);callback dismissed(string);
        public function focus-playlist(){picker.focus-playlist-input();}public function focus-queue(){picker.focus-queue-input();}
        picker:=DestinationPicker {width:parent.width;height:parent.height;shown<=>root.shown;session:root.session;source-ready:true;pending:root.pending;first-playlist-actionable:0;last-playlist-actionable:0;first-queue-actionable:0;last-queue-actionable:0;playlists:root.playlists;queues:root.queues;playlist-revision:root.revision;queue-revision:root.revision;playlist-draft<=>root.playlist-name;queue-draft<=>root.queue-name;validated-playlist-draft:root.playlist-name;validated-queue-draft:root.queue-name;normalized-playlist-name:root.playlist-name;normalized-queue-name:root.queue-name;
            can-create-playlist:root.can-playlist;can-create-queue:root.can-queue;
            issue-request(s)=>{return root.issue(s);}append(s,k,t,r,q)=>{root.added(s,k,t,r,q);}create(s,k,n,q)=>{root.created(s,k,n,q);}dismissed(s)=>{root.dismissed(s);}
        }
    }
}
fn setup() -> PickerHarness {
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
        fn duration_since_start(&self) -> Duration {
            Duration::from_millis(2)
        }
    }
    slint::platform::set_platform(Box::new(Platform)).unwrap();
    let view = PickerHarness::new().unwrap();
    view.set_playlists(ModelRc::new(VecModel::from(vec![DestinationPickerRow {
        token: "p1".into(),
        label: "A playlist".into(),
        ready: true,
        enabled: true,
        ..Default::default()
    }])));
    view.set_queues(ModelRc::new(VecModel::from(vec![
        DestinationPickerRow {
            token: "q1".into(),
            label: "A queue".into(),
            ready: true,
            enabled: true,
            ..Default::default()
        },
        DestinationPickerRow {
            token: "temporary".into(),
            label: "Temporary Queue".into(),
            ready: true,
            enabled: false,
            reason: "Cannot append".into(),
        },
    ])));
    view.window().set_size(slint::PhysicalSize::new(1000, 700));
    view.show().unwrap();
    render(&view);
    view
}
fn render(view: &PickerHarness) {
    slint::platform::update_timers_and_animations();
    view.window().take_snapshot().unwrap();
}
fn key(view: &PickerHarness, key: slint::platform::Key) {
    use slint::platform::WindowEvent;
    view.window()
        .dispatch_event(WindowEvent::KeyPressed { text: key.into() });
    view.window()
        .dispatch_event(WindowEvent::KeyReleased { text: key.into() });
    render(view);
}
fn pointer(view: &PickerHarness, x: f32, y: f32, down: bool) {
    use slint::platform::{PointerEventButton, WindowEvent};
    let position = slint::LogicalPosition::new(x, y);
    view.window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    view.window().dispatch_event(if down {
        WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Left,
        }
    } else {
        WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Left,
        }
    });
    render(view);
}
#[test]
fn interaction_picker_empty_names_accept_typing_but_submission_stays_guarded() {
    let view = setup();
    view.set_playlist_name("".into());
    view.set_queue_name("".into());
    // Production initially projects validate("") == None for both columns.
    view.set_can_playlist(false);
    view.set_can_queue(false);
    render(&view);
    let requests = Rc::new(Cell::new(0));
    let count = requests.clone();
    view.on_issue(move |_| {
        count.set(count.get() + 1);
        "only-after-admission".into()
    });
    let creates = Rc::new(RefCell::new(Vec::new()));
    let out = creates.clone();
    view.on_created(move |s, k, n, q| out.borrow_mut().push((s, k, n, q)));
    fn type_text(view: &PickerHarness, value: &str) {
        use slint::platform::WindowEvent;
        view.window().dispatch_event(WindowEvent::KeyPressed { text: value.into() });
        view.window().dispatch_event(WindowEvent::KeyReleased { text: value.into() });
        render(view);
    }
    view.invoke_focus_playlist();
    type_text(&view, "First Playlist");
    assert_eq!(view.get_playlist_name(), "First Playlist");
    assert_eq!(view.get_queue_name(), "");
    key(&view, slint::platform::Key::Return);
    assert_eq!(requests.get(), 0, "Typing must not grant submission authority");
    view.set_can_playlist(true);
    key(&view, slint::platform::Key::Return);
    assert!(creates.borrow().is_empty(), "Enter in the input does not submit the picker");
    key(&view, slint::platform::Key::Tab);
    key(&view, slint::platform::Key::Return);
    assert_eq!(creates.borrow().len(), 1);
    assert_eq!(creates.borrow()[0].1, DestinationKind::Playlist);
    assert_eq!(creates.borrow()[0].2, "First Playlist");
    view.invoke_focus_queue();
    type_text(&view, "First Queue");
    assert_eq!(view.get_queue_name(), "First Queue");
    key(&view, slint::platform::Key::Return);
    assert_eq!(creates.borrow().len(), 1, "Queue capacity/name admission still applies");
    view.set_pending(true);
    type_text(&view, "Blocked");
    assert_eq!(view.get_queue_name(), "First Queue", "Pending retains input lock");
    key(&view, slint::platform::Key::Return);
    assert_eq!(creates.borrow().len(), 1);
    view.set_pending(false);
    view.set_can_queue(true);
    view.invoke_focus_queue();
    key(&view, slint::platform::Key::Tab);
    key(&view, slint::platform::Key::Return);
    assert_eq!(creates.borrow().len(), 2);
    assert_eq!(creates.borrow()[1].1, DestinationKind::Queue);
    assert_eq!(creates.borrow()[1].2, "First Queue");
    assert_eq!(requests.get(), 2);
}
#[test]
fn interaction_picker_typed_columns_creation_dismiss_and_stale_press() {
    let view = setup();
    let issued = Rc::new(Cell::new(0u64));
    let counter = issued.clone();
    view.on_issue(move |_| {
        counter.set(counter.get() + 1);
        format!("request-{}", counter.get()).into()
    });
    let adds = Rc::new(RefCell::new(Vec::new()));
    let out = adds.clone();
    view.on_added(move |s, k, t, r, q| out.borrow_mut().push((s, k, t, r, q)));
    let creates = Rc::new(RefCell::new(Vec::new()));
    let out = creates.clone();
    view.on_created(move |s, k, n, q| out.borrow_mut().push((s, k, n, q)));
    assert_eq!(view.get_left_create().y, view.get_right_create().y);
    assert_eq!(
        view.get_left_create().height,
        view.get_right_create().height
    );
    for rect in [view.get_left(), view.get_right()] {
        let x = rect.x + rect.width - 24.;
        let y = rect.y + 66.;
        pointer(&view, x, y, true);
        pointer(&view, x, y, false);
    }
    assert_eq!(adds.borrow().len(), 2);
    assert_eq!(adds.borrow()[0].1, DestinationKind::Playlist);
    assert_eq!(adds.borrow()[1].1, DestinationKind::Queue);
    let rect = view.get_left();
    let x = rect.x + rect.width - 24.;
    let y = rect.y + 66.;
    pointer(&view, x, y, true);
    view.set_revision("dest-2".into());
    render(&view);
    pointer(&view, x, y, false);
    assert_eq!(adds.borrow().len(), 2);
    view.invoke_focus_playlist();
    key(&view, slint::platform::Key::Tab);
    key(&view, slint::platform::Key::Return);
    view.invoke_focus_queue();
    key(&view, slint::platform::Key::Tab);
    key(&view, slint::platform::Key::Return);
    assert_eq!(creates.borrow().len(), 2);
    assert_eq!(creates.borrow()[0].1, DestinationKind::Playlist);
    assert_eq!(creates.borrow()[1].1, DestinationKind::Queue);
    assert_eq!(creates.borrow()[0].2, "Playlist 世界");
    assert_eq!(creates.borrow()[1].2, "Queue 世界");
    view.set_pending(true);
    view.invoke_focus_playlist();
    key(&view, slint::platform::Key::Return);
    assert_eq!(creates.borrow().len(), 2);
    let dismissed = Rc::new(Cell::new(0));
    let out = dismissed.clone();
    view.on_dismissed(move |_| out.set(out.get() + 1));
    key(&view, slint::platform::Key::Escape);
    assert!(!view.get_shown());
    assert_eq!(dismissed.get(), 1);
    view.set_pending(false);
    view.set_shown(true);
    view.window().set_size(slint::PhysicalSize::new(400, 600));
    render(&view);
    view.invoke_focus_queue();
    render(&view);
    assert!(view.get_offset() < 0.);
    pointer(&view, 2., 2., true);
    pointer(&view, 2., 2., false);
    assert_eq!(dismissed.get(), 2);
}

#[test]
fn interaction_overview_wrapped_row_slots_ignore_unrelated_checks() {
    let _time = super::platform();
    let view = super::OverviewHarness::new().unwrap();
    let model = Rc::new(VecModel::from(vec![
        super::PlaylistRow {
                count: "".into(),
            token: "row-only".into(),
            name: "Same label".into(),
            ready: true,
            checked: false,
        },
        super::PlaylistRow {
                count: "".into(),
            token: "other-checked".into(),
            name: "Same label".into(),
            ready: true,
            checked: true,
        },
    ]));
    view.set_rows(model.clone().into());
    view.set_selection_pending(true);
    super::show(&view, 300, 500);
    let calls = Rc::new(RefCell::new(Vec::new()));
    let out = calls.clone();
    view.on_row_action(move |action, token, _| out.borrow_mut().push((action, token.to_string())));
    let unit = view.get_row_unit();
    let body_width = 300. - 16. - 24.;
    let left = 8. + 12. + body_width - 3. * unit - 12.;
    let y = 8. + view.get_body_y() + unit + 6. + unit / 2.;
    for slot in 0..3 {
        let x = left + slot as f32 * (unit + 6.) + unit / 2.;
        super::pointer_phase(&view, x, y, true);
        super::pointer_phase(&view, x, y, false);
        super::render(&view);
    }
    assert_eq!(
        calls.borrow().as_slice(),
        &[
            (super::PlaylistAction::AddQueue, "row-only".into()),
            (super::PlaylistAction::Play, "row-only".into()),
            (super::PlaylistAction::Shuffle, "row-only".into())
        ]
    );
    // A checkbox-only publication on another item cannot retarget this row.
    let x = left + unit + 6. + unit / 2.;
    super::pointer_phase(&view, x, y, true);
    slint::Model::set_row_data(
        model.as_ref(),
        1,
        super::PlaylistRow {
                count: "".into(),
            token: "other-checked".into(),
            name: "Same label".into(),
            ready: true,
            checked: false,
        },
    );
    super::render(&view);
    super::pointer_phase(&view, x, y, false);
    super::render(&view);
    assert_eq!(
        calls.borrow().last(),
        Some(&(super::PlaylistAction::Play, "row-only".into()))
    );
    assert_eq!(calls.borrow().len(), 4);
}
