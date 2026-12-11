// GPL-3.0-only. Exact components, software-only platform, no app/backend imports.
#[path = "../../src/ui/queue_presentation.rs"]
mod presentation;
use presentation as queue_presentation;
#[path = "../../src/ui/queue_pointer_watch.rs"]
mod queue_pointer_watch;
use slint::{ComponentHandle, ModelRc, VecModel};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

slint::slint! {
    export { Palette } from "std-widgets.slint";
    import { UiColors } from "../../src/workspace.slint";
    import { QueueChoice, QueueTrackRow } from "../../src/queue_types.slint";
    import { QueueRepeat } from "../../src/repeat_button.slint";
    import { QueuePanel, QueueTrackEntry } from "../../src/queue_panel.slint";
    import { QueuePopup, QueueChoiceEntry } from "../../src/queue_popup.slint";
    import { RepeatButton } from "../../src/repeat_button.slint";
    export component QueueHarness inherits Window {
        preferred-width: 640px; preferred-height: 720px;
        background: UiColors.window; default-font-family: "Segoe UI";
        min-width: 0px; min-height: 0px; max-width: 10000px; max-height: 10000px;
        in property <[QueueChoice]> choices;
        in property <[QueueTrackRow]> rows;
        in-out property <bool> destination;
        in-out property <bool> queue-enabled: true;
        in-out property <bool> has-current: true;
        in-out property <int> users: 2;
        in-out property <string> revision: "catalog-1";
        in-out property <int> speed;
        in-out property <bool> motion-allowed: true;
        in-out property <string> draft;
        in-out property <string> rename;
        in-out property <QueueRepeat> repeat-mode;
        in-out property <float> font-size: 14;
        in-out property <float> sidebar-size: 14;
        default-font-size: root.font-size * 1px;
        out property <bool> shown: popup.shown;
        out property <float> progress: popup.opening-progress;
        out property <bool> active: popup.motion-active;
        out property <bool> header-focused: panel.header-focused;
        out property <bool> can-create: popup.can-create;
        out property <bool> pending: popup.rename-pending;
        out property <string> editing: popup.editing-token;
        out property <bool> name-focused: popup.name-focused;
        out property <bool> close-focused: popup.close-focused;
        out property <bool> first-focused: popup.first-choice-focused;
        out property <bool> close-contained: popup.close-contained;
        out property <float> popup-scroll-y: popup.content-y / 1px;
        out property <string> repeat-label: repeat.state-label;
        out property <float> surface-x: popup.surface-rect.x / 1px;
        out property <float> surface-y: popup.surface-rect.y / 1px;
        out property <float> surface-width: popup.surface-rect.width / 1px;
        out property <float> surface-height: popup.surface-rect.height / 1px;
        out property <float> scroll-y: panel.scroll-y / 1px;
        out property <float> choices-top:popup.choices-top / 1px;
        out property <float> create-x:(popup.create-button-rect.x + popup.create-button-rect.width / 2) / 1px;
        out property <float> create-y:(popup.create-button-rect.y + popup.create-button-rect.height / 2) / 1px;
        out property <float> create-button-height:popup.create-button-rect.height / 1px;
        out property <float> create-input-height:popup.create-input-height / 1px;
        out property <float> selector-height:panel.selector-rect.height / 1px;
        out property <float> selector-right:(panel.selector-rect.x + panel.selector-rect.width) / 1px;
        out property <float> selector-icon:panel.selector-icon-size / 1px;
        callback chosen(string,string);
        callback renamed(string,string,string);
        callback deleted(string,string);
        callback created(string,string);
        callback repeated(QueueRepeat);
        callback underlay;
        callback pointer-watch-arm() -> bool;
        callback pointer-watch-valid() -> bool;
        public function open() { popup.open(); }
        public function dismiss() { popup.dismiss(); }
        public function retire() { popup.retire(); }
        public function cancel-pointer() { popup.cancel-pointer(); }
        public function begin-rename() { popup.begin-rename(1); }
        public function rename-temporary() { popup.begin-rename(2); }
        public function finish-rename() { popup.finish-rename(); }
        public function rename-result(ok: bool) { popup.rename-result(ok); }
        public function create() { popup.submit-create(); }
        public function create-result(ok: bool) { popup.create-result(ok); }
        public function cycle() { repeat.cycle(); }
        public function focus-rows() { panel.focus-rows(); }
        TouchArea { clicked => { root.underlay(); } }
        panel := QueuePanel { x: 12px; y: 12px; width: parent.width - 24px; height: 280px; rows: root.rows; selected-name: "Morning"; sidebar-font-size:root.sidebar-size * 1px; has-current: root.has-current; menu-requested(x,y,w) => { popup.open(); } }
        repeat := RepeatButton { x: 12px; y: 300px; mode: root.repeat-mode; requested(mode) => { root.repeated(mode); } }
        popup := QueuePopup {
            width: parent.width; height: parent.height; anchor-x: 48px; anchor-y: 68px;
            choices: root.choices; revision: root.revision; destination: root.destination; user-count: root.users;
            enabled: root.queue-enabled;
            motion-speed: root.speed; motion-allowed: root.motion-allowed;
            create-draft <=> root.draft; rename-draft <=> root.rename;
            chosen(token,revision) => { root.chosen(token,revision); }
            renamed(token,name,revision) => { root.renamed(token,name,revision); }
            deleted(token,revision) => { root.deleted(token,revision); }
            created(name,revision) => { root.created(name,revision); }
            return-focus => { panel.focus-header(); }
            pointer-watch-arm => { return root.pointer-watch-arm(); }
            pointer-watch-valid => { return root.pointer-watch-valid(); }
        }
    }
    export component RowHarness inherits Window {
        width: 280px; height: 100px;
        in-out property <bool> show-number: true;
        in-out property <bool> current: true;
        in-out property <float> font-size: 14;
        default-font-size: root.font-size * 1px;
        out property <float> number-width: row.number-rect.width / 1px;
        metric := Text { visible:false; text:"-12"; }
        out property <float> number-natural-width:metric.preferred-width / 1px;
        out property <float> title-x: row.title-rect.x / 1px;
        out property <float> title-right: (row.title-rect.x + row.title-rect.width) / 1px;
        out property <float> row-height: row.height / 1px;
        row := QueueTrackEntry { x: 0px; y: 0px; width: parent.width; row-data: {token:"track",title:"Unicode 音楽",relative-number:"-12",current:root.current}; show-number: root.show-number; }
    }
    export component ChoiceHarness inherits Window {
        width: 320px; height: 200px;
        in-out property <bool> temporary;
        in-out property <bool> destination;
        in-out property <bool> editing;
        in-out property <string> draft;
        in-out property <float> font-size: 14;
        default-font-size: root.font-size * 1px;
        out property <bool> editor-focused: choice.editor-focused;
        out property <float> name-x: (choice.name-rect.x + choice.name-rect.width / 2) / 1px;
        out property <float> name-y: (choice.name-rect.y + choice.name-rect.height / 2) / 1px;
        out property <float> edit-x: (choice.edit-rect.x + choice.edit-rect.width / 2) / 1px;
        out property <float> edit-y: (choice.edit-rect.y + choice.edit-rect.height / 2) / 1px;
        out property <float> delete-x: (choice.delete-rect.x + choice.delete-rect.width / 2) / 1px;
        out property <float> delete-y: (choice.delete-rect.y + choice.delete-rect.height / 2) / 1px;
        out property <float> row-height: choice.height / 1px;
        callback chosen;
        callback edited;
        callback deleted;
        callback blurred;
        choice := QueueChoiceEntry {
            x: 0px; y: 0px; width: parent.width;
            choice: {token:"q",name:"Long queue name 音楽",temporary:root.temporary}; enabled: true;
            destination: root.destination; editing: root.editing; draft <=> root.draft;
            chosen => { root.chosen(); } edit => { root.edited(); } delete => { root.deleted(); } blur => { root.blurred(); }
            pointer-release(action) => { if action == 1 { root.chosen(); } else if action == 2 { root.edited(); } else if action == 3 { root.deleted(); } }
            pointer-focus-allowed(action) => { return true; }
        }
        FocusScope { y: 180px; width: 10px; height: 10px; }
    }
    import { AdaptiveButton } from "../../src/adaptive_button.slint";
    import { EqIconButton } from "../../src/eq_icon_button.slint";
    export component DefaultButtonHarness inherits Window {
        width: 240px; height: 120px;
        in-out property <bool> enabled: true;
        callback adaptive;
        callback icon-clicked;
        public function focus-adaptive() { adaptive.focus(); }
        public function focus-icon() { icon.focus-button(); }
        public function invoke-adaptive() { adaptive.accessible-action-default(); }
        public function invoke-icon() { icon.accessible-action-default(); }
        adaptive := AdaptiveButton { x: 0px; y: 0px; width: 160px; label: "Action"; enabled: root.enabled; clicked => { root.adaptive(); } }
        icon := EqIconButton { x: 0px; y: 60px; enabled: root.enabled; glyph: "\u{e70f}"; label: "Edit"; clicked => { root.icon-clicked(); } }
    }
}

fn platform() -> Rc<Cell<Duration>> {
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
    struct Platform {
        time: Rc<Cell<Duration>>,
    }
    impl slint::platform::Platform for Platform {
        fn create_window_adapter(
            &self,
        ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
            Ok(MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer))
        }
        fn duration_since_start(&self) -> Duration {
            self.time.get()
        }
    }
    let time = Rc::new(Cell::new(Duration::ZERO));
    slint::platform::set_platform(Box::new(Platform { time: time.clone() })).unwrap();
    time
}
fn fixture() -> QueueHarness {
    let view = QueueHarness::new().unwrap();
    let watch = Rc::new(queue_pointer_watch::QueuePointerWatch::new());
    let weak = view.as_weak();
    let arm = watch.clone();
    view.on_pointer_watch_arm(move || {
        let Some(view) = weak.upgrade() else {
            return false;
        };
        arm.arm(
            || view.get_choices(),
            || {
                let _ = (
                    view.get_revision(),
                    view.get_destination(),
                    view.get_queue_enabled(),
                    view.get_shown(),
                    view.get_pending(),
                    view.get_draft(),
                    view.get_can_create(),
                );
            },
        )
    });
    view.on_pointer_watch_valid(move || watch.valid());
    view.global::<Palette>()
        .set_color_scheme(slint::language::ColorScheme::Dark);
    view.window().set_size(slint::PhysicalSize::new(640, 720));
    view.set_choices(ModelRc::new(VecModel::from(vec![
        QueueChoice {
            token: "q-b".into(),
            name: "Evening".into(),
            temporary: false,
        },
        QueueChoice {
            token: "q-a".into(),
            name: "Morning".into(),
            temporary: false,
        },
        QueueChoice {
            token: "temp".into(),
            name: "ignored".into(),
            temporary: true,
        },
    ])));
    view.set_rows(ModelRc::new(VecModel::from(vec![
        QueueTrackRow {
            token: "a".into(),
            title: "Earlier".into(),
            relative_number: "-1".into(),
            current: false,
        },
        QueueTrackRow {
            token: "b".into(),
            title: "Current".into(),
            relative_number: "0".into(),
            current: true,
        },
        QueueTrackRow {
            token: "c".into(),
            title: "Later".into(),
            relative_number: "1".into(),
            current: false,
        },
    ])));
    view.show().unwrap();
    view
}
fn render(view: &impl ComponentHandle) {
    slint::platform::update_timers_and_animations();
    let _ = view.window().take_snapshot().unwrap();
}
fn key(view: &impl ComponentHandle, key: slint::platform::Key) {
    use slint::platform::WindowEvent;
    view.window()
        .dispatch_event(WindowEvent::KeyPressed { text: key.into() });
    view.window()
        .dispatch_event(WindowEvent::KeyReleased { text: key.into() });
    slint::platform::update_timers_and_animations();
}
fn click(view: &impl ComponentHandle, x: f32, y: f32) {
    use slint::platform::{PointerEventButton, WindowEvent};
    let position = slint::LogicalPosition::new(x, y);
    view.window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    view.window().dispatch_event(WindowEvent::PointerPressed {
        position,
        button: PointerEventButton::Left,
    });
    view.window().dispatch_event(WindowEvent::PointerReleased {
        position,
        button: PointerEventButton::Left,
    });
    slint::platform::update_timers_and_animations();
}
fn snapshot(view: &impl ComponentHandle, name: &str) {
    if let Some(folder) = std::env::var_os("KOUPHONIC_QUEUE_QA_DIR") {
        use std::io::Write;
        let folder = std::path::PathBuf::from(folder);
        assert!(
            folder.is_absolute()
                && folder.starts_with(std::env::current_dir().unwrap().join("dev/artifacts"))
        );
        let image = view.window().take_snapshot().unwrap();
        let file = std::fs::File::create_new(folder.join(format!("{name}.ppm"))).unwrap();
        let mut file = std::io::BufWriter::new(file);
        write!(file, "P6\n{} {}\n255\n", image.width(), image.height()).unwrap();
        for pixel in image.as_slice() {
            file.write_all(&[pixel.r, pixel.g, pixel.b]).unwrap();
        }
        file.flush().unwrap();
    }
}

#[test]
fn light_queue_selector_renders_neutral_resting_and_hover_colors() {
    let view = fixture();
    view.global::<Palette>()
        .set_color_scheme(slint::language::ColorScheme::Light);
    render(&view);

    // Sample just above the chevron, inside the straight edge of the button.
    let x = (12. + view.get_selector_right() - 8.) as usize;
    let y = 12 + 12 + 6;
    let sample = || {
        let image = view.window().take_snapshot().unwrap();
        let pixel = image.as_slice()[y * image.width() as usize + x];
        [pixel.r, pixel.g, pixel.b]
    };
    assert_eq!(sample(), [238, 238, 240]);
    view.window().dispatch_event(slint::platform::WindowEvent::PointerMoved {
        position: slint::LogicalPosition::new(x as f32, y as f32),
    });
    render(&view);
    assert_eq!(sample(), [222, 222, 225]);
}

#[test]
fn bounded_projection_rejects_before_model_allocation_and_preserves_supplied_order() {
    use presentation::*;
    let a = Choice {
        token: "q",
        name: "音楽",
        temporary: false,
    };
    assert_eq!(admit_catalog(&[a], "revision"), Ok(()));
    assert_eq!(
        admit_catalog(&[a, a], "revision"),
        Err(AdmissionError::Identity)
    );
    assert_eq!(
        admit_catalog(&[a; 18], "revision"),
        Err(AdmissionError::Count)
    );
    assert_eq!(
        admit_catalog(
            &[Choice {
                name: &"x".repeat(513),
                ..a
            }],
            "revision"
        ),
        Err(AdmissionError::Text)
    );
    let t = Track {
        token: "t",
        title: "音楽",
        relative_number: "-120",
        current: true,
    };
    assert_eq!(admit_page(&[t], true), Ok(()));
    assert_eq!(admit_page(&[t], false), Err(AdmissionError::Current));
    assert_eq!(admit_page(&[t; 129], true), Err(AdmissionError::Count));
    assert_eq!(
        admit_page(
            &[Track {
                title: &"x".repeat(4097),
                ..t
            }],
            true
        ),
        Err(AdmissionError::Text)
    );
}

#[test]
fn popup_motion_matches_eq_durations_and_settles_without_idle_animation() {
    let time = platform();
    let view = fixture();
    for (speed, duration) in [(0, 260), (1, 182), (2, 117), (3, 0)] {
        view.set_speed(speed);
        view.invoke_open();
        render(&view);
        if duration > 0 {
            assert!(view.get_progress() < 1.);
            let half = duration / 2;
            time.set(time.get() + Duration::from_millis(half));
            render(&view);
            let expected = 1. - (1. - half as f32 / duration as f32).powi(3);
            assert!(
                (view.get_progress() - expected).abs() < 0.02,
                "speed {speed}, progress {}",
                view.get_progress()
            );
            time.set(time.get() + Duration::from_millis(duration + 1 - half));
        } else {
            time.set(time.get() + Duration::from_millis(1));
        }
        slint::platform::update_timers_and_animations();
        render(&view);
        assert_eq!(view.get_progress(), 1.);
        assert!(!view.get_active());
        assert!(!view.window().has_active_animations());
        view.invoke_dismiss();
        render(&view);
    }
    view.set_motion_allowed(false);
    view.set_speed(0);
    view.invoke_open();
    render(&view);
    assert_eq!(view.get_progress(), 1.);
    assert!(!view.window().has_active_animations());
    view.invoke_dismiss();
    render(&view);
    view.set_motion_allowed(true);
    view.invoke_open();
    render(&view);
    time.set(time.get() + Duration::from_millis(60));
    slint::platform::update_timers_and_animations();
    render(&view);
    assert!(
        view.get_progress() > 0. && view.get_progress() < 1.,
        "midpoint {}",
        view.get_progress()
    );
    view.set_motion_allowed(false);
    slint::platform::update_timers_and_animations();
    render(&view);
    assert_eq!(view.get_progress(), 1.);
    // Slint's global active flag clears on the next distinct frame tick.
    time.set(time.get() + Duration::from_millis(1));
    render(&view);
    assert!(!view.window().has_active_animations());
    view.set_motion_allowed(true);
    time.set(time.get() + Duration::from_millis(1));
    render(&view);
    assert_eq!(view.get_progress(), 1.);
    assert!(!view.window().has_active_animations());
}

#[test]
fn escape_outside_focus_return_and_repeat_acknowledgement() {
    platform();
    let view = fixture();
    view.set_motion_allowed(false);
    let under = Rc::new(Cell::new(0));
    let observed = under.clone();
    view.on_underlay(move || observed.set(observed.get() + 1));
    view.invoke_open();
    render(&view);
    assert!(view.get_first_focused());
    click(&view, view.get_surface_x() + 2., view.get_surface_y() + 2.);
    assert!(view.get_shown());
    assert_eq!(under.get(), 0);
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed {
            text: slint::platform::Key::Shift.into(),
        });
    key(&view, slint::platform::Key::Tab);
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyReleased {
            text: slint::platform::Key::Shift.into(),
        });
    assert!(view.get_close_focused());
    key(&view, slint::platform::Key::Tab);
    assert!(view.get_first_focused());
    key(&view, slint::platform::Key::Escape);
    render(&view);
    assert!(!view.get_shown());
    assert!(view.get_header_focused());
    view.invoke_open();
    render(&view);
    click(&view, 620., 680.);
    render(&view);
    assert!(!view.get_shown());
    assert!(view.get_header_focused());
    assert_eq!(under.get(), 0);
    let modes = Rc::new(RefCell::new(Vec::new()));
    let observed = modes.clone();
    view.on_repeated(move |mode| observed.borrow_mut().push(mode));
    for (mode, label, next) in [
        (QueueRepeat::Off, "Off", QueueRepeat::Queue),
        (QueueRepeat::Queue, "Queue", QueueRepeat::One),
        (QueueRepeat::One, "One", QueueRepeat::Off),
    ] {
        view.set_repeat_mode(mode);
        assert_eq!(view.get_repeat_label(), label);
        view.invoke_cycle();
        assert_eq!(view.get_repeat_mode(), mode);
        assert_eq!(modes.borrow().last(), Some(&next));
    }
}

#[test]
fn create_cap_rename_single_commit_and_stale_catalog_dismissal() {
    platform();
    let view = fixture();
    view.set_motion_allowed(false);
    view.invoke_open();
    render(&view);
    let creates = Rc::new(RefCell::new(Vec::new()));
    let observed = creates.clone();
    view.on_created(move |name, stamp| {
        observed
            .borrow_mut()
            .push((name.to_string(), stamp.to_string()))
    });
    view.set_users(16);
    view.set_draft("New".into());
    view.invoke_create();
    assert!(!view.get_can_create());
    assert!(creates.borrow().is_empty());
    view.set_users(15);
    view.invoke_create();
    view.invoke_create();
    assert_eq!(creates.borrow().len(), 1);
    view.invoke_create_result(false);
    assert_eq!(view.get_draft(), "New");
    let renames = Rc::new(RefCell::new(Vec::new()));
    let observed = renames.clone();
    view.on_renamed(move |token, name, stamp| {
        observed
            .borrow_mut()
            .push((token.to_string(), name.to_string(), stamp.to_string()))
    });
    view.invoke_begin_rename();
    render(&view);
    view.set_rename("New 音楽".into());
    key(&view, slint::platform::Key::Tab);
    view.invoke_finish_rename();
    assert_eq!(renames.borrow().len(), 1);
    assert!(view.get_pending());
    assert_eq!(
        renames.borrow()[0],
        (
            "q-a".to_string(),
            "New 音楽".to_string(),
            "catalog-1".to_string()
        )
    );
    view.invoke_rename_result(false);
    assert_eq!(view.get_rename(), "New 音楽");
    view.invoke_begin_rename();
    render(&view);
    assert_eq!(view.get_rename(), "New 音楽");
    key(&view, slint::platform::Key::Tab);
    assert!(!view.get_pending(), "Tab is not confirmation");
    view.invoke_finish_rename();
    view.invoke_rename_result(true);
    assert_eq!(view.get_editing(), "");
    view.invoke_rename_temporary();
    assert_eq!(view.get_editing(), "");
    view.invoke_begin_rename();
    render(&view);
    let old_count = renames.borrow().len();
    view.set_revision("catalog-2".into());
    slint::platform::update_timers_and_animations();
    render(&view);
    assert!(!view.get_shown());
    assert_eq!(
        renames.borrow().len(),
        old_count,
        "retirement cannot commit a stale draft"
    );
    let old_creates = creates.borrow().len();
    view.invoke_create_result(false);
    view.invoke_create();
    view.invoke_begin_rename();
    view.invoke_finish_rename();
    assert_eq!(creates.borrow().len(), old_creates);
    assert_eq!(renames.borrow().len(), old_count);
}

#[test]
fn relative_column_hides_without_current_and_scales_in_narrow_layout() {
    use slint::language::ColorScheme;

    platform();
    let view = RowHarness::new().unwrap();
    view.window().set_size(slint::PhysicalSize::new(280, 100));
    view.show().unwrap();
    for (scheme, expected) in [
        (ColorScheme::Dark, (0x41, 0x40, 0x41)),
        (ColorScheme::Light, (0xde, 0xde, 0xe1)),
    ] {
        view.global::<Palette>().set_color_scheme(scheme);
        render(&view);
        let selected = view.window().take_snapshot().unwrap().as_slice()[10 * 280 + 270];
        assert_eq!((selected.r, selected.g, selected.b), expected);
    }
    for size in [14., 40.] {
        view.set_font_size(size);
        render(&view);
        assert_eq!(view.get_number_width(), view.get_number_natural_width());
        assert!((view.get_title_x() - view.get_number_width() - 14.).abs() < 0.01);
        assert!(view.get_title_right() <= 280.);
        assert!(view.get_row_height() >= size + 8.);
        assert!(view.get_row_height() < size * 1.5 + 12.);
    }
    view.set_show_number(false);
    view.set_current(false);
    render(&view);
    assert_eq!(view.get_number_width(), 0.);
    assert_eq!(view.get_title_x(), 8.);
}

#[test]
fn independent_name_edit_delete_hits_and_blur_retains_draft_at_regular_and_large_text() {
    platform();
    let view = ChoiceHarness::new().unwrap();
    view.window().set_size(slint::PhysicalSize::new(320, 220));
    view.show().unwrap();
    let hits = Rc::new(RefCell::new(Vec::new()));
    let observed = hits.clone();
    view.on_chosen(move || observed.borrow_mut().push("name"));
    let observed = hits.clone();
    view.on_edited(move || observed.borrow_mut().push("edit"));
    let observed = hits.clone();
    view.on_deleted(move || observed.borrow_mut().push("delete"));
    let blur = Rc::new(Cell::new(0));
    let observed = blur.clone();
    view.on_blurred(move || observed.set(observed.get() + 1));
    for size in [14., 40.] {
        view.set_font_size(size);
        render(&view);
        assert!(view.get_row_height() <= 220.);
        snapshot(&view, &format!("choice-{size}"));
        click(&view, view.get_edit_x(), view.get_edit_y());
        click(&view, view.get_delete_x(), view.get_delete_y());
        click(&view, view.get_name_x(), view.get_name_y());
        assert_eq!(&*hits.borrow(), &["edit", "delete", "name"]);
        hits.borrow_mut().clear();
        view.set_editing(true);
        render(&view);
        assert!(view.get_editor_focused());
        key(&view, slint::platform::Key::Tab);
        render(&view);
        assert!(!view.get_editor_focused());
        assert_eq!(blur.get(), 0, "focus loss is not confirmation");
        view.set_editing(false);
        hits.borrow_mut().clear();
    }
    view.set_font_size(14.);
    view.set_temporary(true);
    render(&view);
    click(&view, view.get_edit_x(), view.get_edit_y());
    assert!(!hits.borrow().contains(&"edit"));
    hits.borrow_mut().clear();
    view.set_destination(true);
    render(&view);
    click(&view, view.get_name_x(), view.get_name_y());
    assert!(hits.borrow().is_empty());
    view.set_temporary(false);
    render(&view);
    click(&view, view.get_name_x(), view.get_name_y());
    assert_eq!(&*hits.borrow(), &["name"]);
}

#[test]
fn popup_mru_destination_cap_focus_and_bounded_scaled_surface() {
    platform();
    let view = fixture();
    view.set_motion_allowed(false);
    let background_pixel = || {
        *view
            .window()
            .take_snapshot()
            .unwrap()
            .as_slice()
            .last()
            .unwrap()
    };
    let closed_background = background_pixel();
    let chosen = Rc::new(RefCell::new(Vec::new()));
    let observed = chosen.clone();
    view.on_chosen(move |token, _| observed.borrow_mut().push(token.to_string()));
    view.invoke_open();
    render(&view);
    assert_eq!(background_pixel(), closed_background);
    assert_eq!(view.get_choices_top() - view.get_surface_y(), 6.);
    assert_eq!(view.get_create_button_height(), 40.);
    assert_eq!(view.get_create_button_height(), view.get_create_input_height());
    snapshot(&view, "catalog-normal");
    key(&view, slint::platform::Key::Return);
    assert_eq!(&*chosen.borrow(), &["q-b".to_string()]);
    assert!(!view.get_shown());
    let original_choices = view.get_choices();
    view.set_destination(true);
    view.set_choices(ModelRc::new(VecModel::from(vec![
        QueueChoice {
            token: "temp".into(),
            name: "ignored".into(),
            temporary: true,
        },
        QueueChoice {
            token: "q-b".into(),
            name: "Evening".into(),
            temporary: false,
        },
    ])));
    view.invoke_open();
    render(&view);
    assert_ne!(background_pixel(), closed_background);
    assert_eq!(view.get_choices_top() - view.get_surface_y(), 16.);
    snapshot(&view, "destination-normal");
    key(&view, slint::platform::Key::Return);
    assert_eq!(chosen.borrow().len(), 2);
    assert_eq!(chosen.borrow().last().unwrap(), "q-b");
    view.set_choices(original_choices);
    view.set_destination(false);
    view.set_users(16);
    view.invoke_open();
    render(&view);
    assert!(view.get_first_focused());
    key(&view, slint::platform::Key::Escape);
    for (width, height, font, scale) in [
        (240, 340, 40., 1.),
        (640, 720, 14., 1.5),
        (640, 720, 40., 2.),
    ] {
        view.window()
            .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged {
                scale_factor: scale,
            });
        view.window().set_size(slint::PhysicalSize::new(
            (width as f32 * scale) as u32,
            (height as f32 * scale) as u32,
        ));
        view.set_font_size(font);
        view.invoke_open();
        render(&view);
        assert_eq!(view.get_create_button_height(), view.get_create_input_height());
        assert!(view.get_create_button_height() >= font);
        assert!(view.get_surface_x() >= 0. && view.get_surface_y() >= 0.);
        assert!(
            view.get_surface_x() + view.get_surface_width() <= width as f32 + 0.5,
            "surface {} + {} at width {width}, scale {scale}",
            view.get_surface_x(),
            view.get_surface_width()
        );
        assert!(view.get_surface_y() + view.get_surface_height() <= height as f32 + 0.5);
        snapshot(&view, &format!("catalog-{width}-{font}-{scale}"));
        view.window()
            .dispatch_event(slint::platform::WindowEvent::KeyPressed {
                text: slint::platform::Key::Shift.into(),
            });
        key(&view, slint::platform::Key::Tab);
        view.window()
            .dispatch_event(slint::platform::WindowEvent::KeyReleased {
                text: slint::platform::Key::Shift.into(),
            });
        render(&view);
        assert!(view.get_close_focused());
        assert!(view.get_close_contained());
        let close_scroll = view.get_popup_scroll_y();
        key(&view, slint::platform::Key::Tab);
        render(&view);
        assert!(view.get_first_focused());
        assert!(view.get_popup_scroll_y() >= close_scroll && view.get_popup_scroll_y() <= 0.);
        key(&view, slint::platform::Key::Escape);
        assert!(view.get_header_focused());
    }
}

#[test]
fn queue_track_keyboard_scroll_does_not_change_current_projection() {
    platform();
    let view = fixture();
    view.set_rows(ModelRc::new(VecModel::from(
        (0..128)
            .map(|index| QueueTrackRow {
                token: format!("track-{index}").into(),
                title: format!("Track {index}").into(),
                relative_number: format!("{}", index - 64).into(),
                current: index == 64,
            })
            .collect::<Vec<_>>(),
    )));
    render(&view);
    view.invoke_focus_rows();
    key(&view, slint::platform::Key::End);
    render(&view);
    assert!(view.get_scroll_y() < 0.);
    key(&view, slint::platform::Key::Home);
    render(&view);
    assert_eq!(view.get_scroll_y(), 0.);
    assert!(view.get_has_current());
    snapshot(&view, "queue-tracks");
}

#[test]
fn review_immediate_rename_rejection_enter_submits_once() {
    platform();
    let view = fixture();
    view.set_motion_allowed(false);
    view.invoke_open();
    render(&view);
    let calls = Rc::new(Cell::new(0));
    let observed = calls.clone();
    let weak = view.as_weak();
    view.on_renamed(move |_, _, _| {
        observed.set(observed.get() + 1);
        weak.unwrap().invoke_rename_result(false);
    });
    view.invoke_begin_rename();
    render(&view);
    view.set_rename(" ".into());
    key(&view, slint::platform::Key::Return);
    render(&view);
    println!("Immediate rejection Enter callbacks: {}", calls.get());
    assert_eq!(
        calls.get(),
        1,
        "One Enter/blur gesture must submit once even when host validation rejects immediately"
    );
}

#[test]
fn rename_enter_only_and_dismissal_discard_with_original_acknowledgments() {
    platform();
    // None represents a result delivered after the originating UI dispatch.
    for result in [Some(false), Some(true), None] {
        for gesture in ["Enter", "Tab", "Pointer", "Escape", "Outside"] {
            let view = fixture();
            view.set_motion_allowed(false);
            view.invoke_open();
            render(&view);
            let calls = Rc::new(RefCell::new(Vec::new()));
            let observed = calls.clone();
            let weak = view.as_weak();
            view.on_renamed(move |token, name, stamp| {
                observed.borrow_mut().push((
                    token.to_string(),
                    name.to_string(),
                    stamp.to_string(),
                ));
                if let Some(accepted) = result {
                    weak.unwrap().invoke_rename_result(accepted);
                }
            });
            view.invoke_begin_rename();
            render(&view);
            view.set_rename("Draft 音楽".into());
            match gesture {
                "Enter" => key(&view, slint::platform::Key::Return),
                "Tab" => key(&view, slint::platform::Key::Tab),
                // Creation input: a different enabled control inside the surface.
                "Pointer" => click(&view, 90., view.get_create_y()),
                "Escape" => key(&view, slint::platform::Key::Escape),
                "Outside" => click(&view, 620., 680.),
                _ => unreachable!(),
            }
            render(&view);
            let initial = usize::from(gesture == "Enter");
            assert_eq!(
                calls.borrow().len(),
                initial,
                "{gesture}, result {result:?}"
            );
            if initial == 1 {
                assert_eq!(
                    calls.borrow()[0],
                    ("q-a".into(), "Draft 音楽".into(), "catalog-1".into())
                );
            }
            if result.is_none() && initial == 1 {
                assert!(view.get_pending());
                view.invoke_rename_result(false);
                render(&view);
                assert_eq!(
                    calls.borrow().len(),
                    1,
                    "deferred rejection must not resubmit"
                );
            }
            assert!(!view.get_pending());
            if gesture == "Escape" || gesture == "Outside" || (initial == 1 && result == Some(true))
            {
                assert_eq!(view.get_editing(), "");
                assert_eq!(view.get_rename(), "");
            } else {
                assert_eq!(view.get_rename(), "Draft 音楽");
            }
            if !view.get_shown() {
                view.invoke_open();
                render(&view);
            }
            view.invoke_begin_rename();
            render(&view);
            if gesture != "Escape"
                && gesture != "Outside"
                && !(initial == 1 && result == Some(true))
            {
                assert_eq!(view.get_rename(), "Draft 音楽");
            }
            view.set_rename("Retry 音楽".into());
            key(&view, slint::platform::Key::Return);
            render(&view);
            assert_eq!(
                calls.borrow().len(),
                initial + 1,
                "explicit retry: {gesture}, result {result:?}"
            );
            assert_eq!(calls.borrow()[initial].1, "Retry 音楽");
            if result.is_none() {
                view.invoke_rename_result(true);
            }
            view.invoke_rename_result(true);
            view.invoke_dismiss();
            view.hide().unwrap();
            println!("{gesture}, result {result:?}: one initial request and one explicit retry");
        }
    }
}

#[test]
fn review_queue_press_release_catalog_replacement() {
    use slint::{
        Model,
        platform::{PointerEventButton, WindowEvent},
    };
    platform();
    let mut invalidated = Vec::new();
    for action in ["Select", "Delete", "Destination"] {
        for update in [
            "unchanged-control",
            "same-revision",
            "revision-render",
            "revision-no-render",
            "revision-reopen",
        ] {
            let view = fixture();
            view.set_motion_allowed(false);
            view.set_destination(action == "Destination");
            let model = Rc::new(VecModel::from(vec![QueueChoice {
                token: "pressed-A".into(),
                name: "Queue A".into(),
                temporary: false,
            }]));
            view.set_choices(ModelRc::from(model.clone()));
            let calls = Rc::new(RefCell::new(Vec::new()));
            let observed = calls.clone();
            view.on_chosen(move |token, stamp| {
                observed
                    .borrow_mut()
                    .push(("chosen", token.to_string(), stamp.to_string()))
            });
            let observed = calls.clone();
            view.on_deleted(move |token, stamp| {
                observed
                    .borrow_mut()
                    .push(("deleted", token.to_string(), stamp.to_string()))
            });
            view.invoke_open();
            render(&view);
            let position = slint::LogicalPosition::new(
                match action {
                    "Delete" => 332.,
                    "Destination" => view.get_surface_x() + view.get_surface_width() / 2.,
                    _ => 120.,
                },
                view.get_choices_top() + 20.,
            );
            view.window()
                .dispatch_event(WindowEvent::PointerMoved { position });
            view.window().dispatch_event(WindowEvent::PointerPressed {
                position,
                button: PointerEventButton::Left,
            });
            if update != "unchanged-control" {
                model.set_row_data(
                    0,
                    QueueChoice {
                        token: "replacement-B".into(),
                        name: "Queue B".into(),
                        temporary: false,
                    },
                );
            }
            if update.starts_with("revision-") {
                view.set_revision("catalog-2".into());
            }
            if update != "revision-no-render" {
                render(&view);
            }
            let shown_before_release = view.get_shown();
            if update == "revision-reopen" {
                view.invoke_open();
                render(&view);
            }
            view.window().dispatch_event(WindowEvent::PointerReleased {
                position,
                button: PointerEventButton::Left,
            });
            render(&view);
            println!(
                "{action}, {update}: shown before release {shown_before_release}, callbacks {:?}",
                calls.borrow()
            );
            if update == "unchanged-control" {
                assert_eq!(calls.borrow().len(), 1, "baseline actual hit {action}");
                assert_eq!(calls.borrow()[0].1, "pressed-A");
            } else if update.starts_with("revision-") && !calls.borrow().is_empty() {
                invalidated.push(format!("{action}/{update}: {:?}", calls.borrow()));
            }
            view.hide().unwrap();
        }
    }
    assert!(
        invalidated.is_empty(),
        "Invalidated gestures emitted actions: {invalidated:?}"
    );
}

#[test]
fn pointer_capture_invalidation_is_latched_across_aba_lifetimes_and_state_changes() {
    use slint::{
        Model,
        platform::{PointerEventButton, WindowEvent},
    };
    platform();
    for action in ["Select", "Delete", "Destination", "Edit"] {
        for update in [
            "unchanged",
            "row-aba",
            "row-aba-no-render",
            "temporary-destination",
            "model-aba-no-render",
            "revision-aba",
            "revision-aba-no-render",
            "hide",
            "hide-reopen",
            "retire-reopen",
            "disable",
            "disable-reenable",
            "disable-aba-no-render",
            "context-aba",
            "context-aba-no-render",
            "cancel",
            "pointer-exit",
            "release-outside",
        ] {
            let view = fixture();
            view.set_motion_allowed(false);
            view.set_destination(action == "Destination");
            let a = QueueChoice {
                token: "pressed-A".into(),
                name: "Queue A".into(),
                temporary: false,
            };
            let b = QueueChoice {
                token: "replacement-B".into(),
                name: "Queue B".into(),
                temporary: false,
            };
            let model = Rc::new(VecModel::from(vec![a.clone()]));
            view.set_choices(ModelRc::from(model.clone()));
            let calls = Rc::new(RefCell::new(Vec::new()));
            let observed = calls.clone();
            view.on_chosen(move |token, stamp| {
                observed
                    .borrow_mut()
                    .push((token.to_string(), stamp.to_string()))
            });
            let observed = calls.clone();
            view.on_deleted(move |token, stamp| {
                observed
                    .borrow_mut()
                    .push((token.to_string(), stamp.to_string()))
            });
            view.invoke_open();
            render(&view);
            let position = slint::LogicalPosition::new(
                match action {
                    "Delete" => 332.,
                    "Edit" => 285.,
                    "Destination" => view.get_surface_x() + view.get_surface_width() / 2.,
                    _ => 120.,
                },
                view.get_choices_top() + 20.,
            );
            view.window()
                .dispatch_event(WindowEvent::PointerMoved { position });
            view.window().dispatch_event(WindowEvent::PointerPressed {
                position,
                button: PointerEventButton::Left,
            });
            match update {
                "unchanged" => {}
                "row-aba" => {
                    model.set_row_data(0, b);
                    render(&view);
                    model.set_row_data(0, a);
                    render(&view);
                }
                "row-aba-no-render" => {
                    model.set_row_data(0, b);
                    model.set_row_data(0, a);
                }
                "temporary-destination" => {
                    model.set_row_data(
                        0,
                        QueueChoice {
                            temporary: true,
                            ..a
                        },
                    );
                }
                "model-aba-no-render" => {
                    view.set_choices(ModelRc::new(VecModel::from(vec![b])));
                    view.set_choices(ModelRc::from(model.clone()));
                }
                "revision-aba" => {
                    view.set_revision("catalog-2".into());
                    render(&view);
                    view.set_revision("catalog-1".into());
                    view.invoke_open();
                    render(&view);
                }
                "revision-aba-no-render" => {
                    view.set_revision("catalog-2".into());
                    view.set_revision("catalog-1".into());
                }
                "hide" => view.invoke_dismiss(),
                "hide-reopen" => {
                    view.invoke_dismiss();
                    view.invoke_open();
                    render(&view);
                }
                "retire-reopen" => {
                    view.invoke_retire();
                    view.invoke_open();
                    render(&view);
                }
                "disable" => {
                    view.set_queue_enabled(false);
                    render(&view);
                }
                "disable-reenable" => {
                    view.set_queue_enabled(false);
                    render(&view);
                    view.set_queue_enabled(true);
                    view.invoke_open();
                    render(&view);
                }
                "disable-aba-no-render" => {
                    view.set_queue_enabled(false);
                    view.set_queue_enabled(true);
                }
                "context-aba" => {
                    view.set_destination(!view.get_destination());
                    render(&view);
                    view.set_destination(action == "Destination");
                    view.invoke_open();
                    render(&view);
                }
                "context-aba-no-render" => {
                    view.set_destination(!view.get_destination());
                    view.set_destination(action == "Destination");
                }
                "cancel" => {
                    view.invoke_cancel_pointer();
                }
                "pointer-exit" => {
                    view.window().dispatch_event(WindowEvent::PointerExited);
                }
                "release-outside" => {
                    view.window().dispatch_event(WindowEvent::PointerMoved {
                        position: slint::LogicalPosition::new(620., 680.),
                    });
                }
                _ => unreachable!(),
            }
            let release = if update == "release-outside" {
                slint::LogicalPosition::new(620., 680.)
            } else {
                position
            };
            view.window().dispatch_event(WindowEvent::PointerReleased {
                position: release,
                button: PointerEventButton::Left,
            });
            render(&view);
            view.window().dispatch_event(WindowEvent::PointerReleased {
                position: release,
                button: PointerEventButton::Left,
            });
            render(&view);
            let actual = if action == "Edit" {
                usize::from(!view.get_editing().is_empty())
            } else {
                calls.borrow().len()
            };
            assert_eq!(
                actual,
                usize::from(update == "unchanged"),
                "{action}/{update}: {:?}, editing {}",
                calls.borrow(),
                view.get_editing()
            );
            view.hide().unwrap();
        }
    }
}

#[test]
fn invalidated_pointer_does_not_block_fresh_keyboard_and_watch_is_fail_closed() {
    use slint::{
        Model,
        platform::{PointerEventButton, WindowEvent},
    };
    platform();
    for action in ["Select", "Delete", "Destination", "Edit"] {
        let view = fixture();
        view.set_motion_allowed(false);
        view.set_destination(action == "Destination");
        let model = Rc::new(VecModel::from(vec![QueueChoice {
            token: "A".into(),
            name: "Queue A".into(),
            temporary: false,
        }]));
        view.set_choices(ModelRc::from(model.clone()));
        let calls = Rc::new(RefCell::new(Vec::new()));
        let observed = calls.clone();
        view.on_chosen(move |token, stamp| {
            observed
                .borrow_mut()
                .push((token.to_string(), stamp.to_string()))
        });
        let observed = calls.clone();
        view.on_deleted(move |token, stamp| {
            observed
                .borrow_mut()
                .push((token.to_string(), stamp.to_string()))
        });
        view.invoke_open();
        render(&view);
        let position = slint::LogicalPosition::new(
            match action {
                "Delete" => 332.,
                "Edit" => 285.,
                _ => 120.,
            },
            view.get_choices_top() + 20.,
        );
        view.window().dispatch_event(WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Left,
        });
        model.set_row_data(
            0,
            QueueChoice {
                token: "B".into(),
                name: "Queue B".into(),
                temporary: false,
            },
        );
        view.set_revision("catalog-2".into());
        render(&view);
        view.invoke_open();
        render(&view);
        view.window().dispatch_event(WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Left,
        });
        render(&view);
        assert!(calls.borrow().is_empty());
        assert_eq!(view.get_editing(), "");
        if action == "Edit" || action == "Delete" {
            key(&view, slint::platform::Key::Tab);
        }
        if action == "Delete" {
            key(&view, slint::platform::Key::Tab);
        }
        key(&view, slint::platform::Key::Return);
        render(&view);
        if action == "Edit" {
            assert_eq!(view.get_editing(), "B");
        } else {
            assert_eq!(&*calls.borrow(), &[("B".into(), "catalog-2".into())]);
        }
        view.hide().unwrap();
    }
    let view = fixture();
    view.set_motion_allowed(false);
    view.on_pointer_watch_arm(|| false);
    let calls = Rc::new(Cell::new(0));
    let observed = calls.clone();
    view.on_chosen(move |_, _| observed.set(observed.get() + 1));
    view.invoke_open();
    render(&view);
    click(&view, 120., view.get_choices_top() + 20.);
    assert_eq!(calls.get(), 0);
    key(&view, slint::platform::Key::Return);
    assert_eq!(
        calls.get(),
        1,
        "unbound watch blocks pointers, not fresh keyboard actions"
    );
}

#[test]
fn shared_button_pointer_keyboard_and_accessibility_defaults_remain_enabled_guarded() {
    platform();
    let view = DefaultButtonHarness::new().unwrap();
    view.window().set_size(slint::PhysicalSize::new(240, 120));
    view.show().unwrap();
    render(&view);
    let a = Rc::new(Cell::new(0));
    let observed = a.clone();
    view.on_adaptive(move || observed.set(observed.get() + 1));
    let e = Rc::new(Cell::new(0));
    let observed = e.clone();
    view.on_icon_clicked(move || observed.set(observed.get() + 1));
    click(&view, 60., 20.);
    click(&view, 20., 80.);
    assert_eq!((a.get(), e.get()), (1, 1));
    view.invoke_focus_adaptive();
    key(&view, slint::platform::Key::Space);
    view.invoke_focus_icon();
    key(&view, slint::platform::Key::Return);
    assert_eq!((a.get(), e.get()), (2, 2));
    view.invoke_invoke_adaptive();
    view.invoke_invoke_icon();
    assert_eq!((a.get(), e.get()), (3, 3));
    view.set_enabled(false);
    render(&view);
    click(&view, 60., 20.);
    click(&view, 20., 80.);
    view.invoke_invoke_adaptive();
    view.invoke_invoke_icon();
    assert_eq!((a.get(), e.get()), (3, 3));
}

#[test]
fn repair_sidebar_selector_metrics_and_empty_popup_focus_fallback() {
    platform();
    let view = fixture();
    view.set_motion_allowed(false);
    let mut previous = 0.;
    for sidebar in [10., 14., 40.] {
        view.set_sidebar_size(sidebar);
        render(&view);
        assert!((view.get_selector_icon() - sidebar * 20. / 14.).abs() < 0.01);
        assert!(view.get_selector_height() >= previous);
        assert!(view.get_selector_right() <= 616.);
        previous = view.get_selector_height();
    }
    let sidebar_geometry = (view.get_selector_height(), view.get_selector_icon());
    view.set_font_size(40.);
    render(&view);
    assert_eq!(
        sidebar_geometry,
        (view.get_selector_height(), view.get_selector_icon()),
        "The selector uses the size passed to the panel"
    );
    for users in [-1, 16] {
        view.set_choices(ModelRc::default());
        view.set_users(users);
        view.invoke_open();
        render(&view);
        assert!(view.get_shown());
        assert!(
            view.get_close_focused(),
            "focusable popup fallback without a Close control"
        );
        key(&view, slint::platform::Key::Tab);
        assert!(view.get_shown());
        key(&view, slint::platform::Key::Escape);
        assert!(!view.get_shown());
        assert!(view.get_header_focused());
    }
}

#[test]
fn create_and_dismiss_pointer_gestures_cannot_cross_openings_or_draft_aba() {
    use slint::platform::{PointerEventButton, WindowEvent};
    platform();
    for action in ["Create", "Outside"] {
        for update in ["unchanged", "reopen", "draft-aba"] {
            let view = fixture();
            view.set_motion_allowed(false);
            view.invoke_open();
            view.set_draft("New A".into());
            render(&view);
            let calls = Rc::new(RefCell::new(Vec::new()));
            let observed = calls.clone();
            view.on_created(move |name, stamp| {
                observed
                    .borrow_mut()
                    .push((name.to_string(), stamp.to_string()))
            });
            let position = match action {
                "Create" => slint::LogicalPosition::new(view.get_create_x(), view.get_create_y()),
                _ => slint::LogicalPosition::new(620., 680.),
            };
            view.window().dispatch_event(WindowEvent::PointerPressed {
                position,
                button: PointerEventButton::Left,
            });
            if update == "reopen" {
                view.invoke_dismiss();
                view.invoke_open();
                render(&view);
            }
            if update == "draft-aba" {
                view.set_draft("New B".into());
                view.set_draft("New A".into());
            }
            view.window().dispatch_event(WindowEvent::PointerReleased {
                position,
                button: PointerEventButton::Left,
            });
            render(&view);
            if action == "Create" {
                assert_eq!(
                    calls.borrow().len(),
                    usize::from(update == "unchanged"),
                    "{action}/{update}"
                );
                if update == "unchanged" {
                    assert_eq!(calls.borrow()[0], ("New A".into(), "catalog-1".into()));
                }
            } else {
                assert_eq!(view.get_shown(), update != "unchanged", "{action}/{update}");
            }
            view.hide().unwrap();
        }
    }
}
