//! GPL-3.0-only. Real popup controls and key propagation on the software backend.
use slint::ComponentHandle;

slint::slint! {
    export { MainWindow, PlaylistRow, PlaylistAction } from "../../src/main_window.slint";
    import { Button } from "std-widgets.slint";
    import { EqPanel } from "../../src/eq_panel.slint";
    import { AnimatedComboBox } from "../../src/animated_combo.slint";
    import { CollectionOverview } from "../../src/collection_overview.slint";
    import { PlaylistRow } from "../../src/playlist_types.slint";
    export component PendingOverviewHarness inherits Window {
        width:900px;height:320px;
        in property <[PlaylistRow]> rows;
        in-out property <bool> checks-ready:true;
        out property <bool> pending:overview.focus-transfer-pending;
        out property <int> focused:overview.focused-value;
        in-out property <int> fallback;
        callback action(int,string,string,string);
        public function focus-row(index:int){overview.focus-value(index);}
        public function focus-check(index:int){overview.focus-control(index,4);}
        route:=FocusScope {
            width:parent.width;height:parent.height;
            key-pressed(event)=>{if event.modifiers.control && event.text=="p" {root.fallback+=1;return accept;}reject}
            overview:=CollectionOverview {
                width:parent.width;height:parent.height;playlist-rows:root.rows;
                scope:"scope-one";display:"display-one";navigation:"visit-one";
                selection-ready:root.checks-ready;
                item-action(action,token,scope,display)=>{root.action(action,token,scope,display);}
            }
        }
    }
    export component EqKeyboardHarness inherits Window {
        width:root.compact ? 624px : 900px; height:root.compact ? 441px : 820px;
        default-font-size:root.compact ? 40px : 14px;
        in property <bool> compact;
        in property <bool> presented:true;
        in-out property <bool> ready;
        in-out property <bool> recovery;
        in-out property <bool> bypass;
        in-out property <int> underlying-wheels;
        out property <length> graph-y:panel.plot-y;
        out property <length> viewport-bottom:panel.y + panel.viewport-height;
        out property <length> panel-bottom:panel.y + panel.height;
        out property <length> panel-right:panel.x + panel.width;
        out property <bool> outside-focused:before.has-focus || after.has-focus;
        callback dismiss-requested;
        public function open(){panel.focus-first();}
        TouchArea { scroll-event(event) => {root.underlying-wheels += 1; return accept;} }
        before:=Button{x:0px;y:0px;width:200px;height:40px;text:"Before modal";}
        panel:=EqPanel {
            x:root.compact ? 25px : 0px; y:root.compact ? 24px : 50px;
            width:parent.width - 2 * self.x; height:parent.height - 2 * self.y;
            presented:root.presented;
            available:root.ready;readback-available:root.recovery;processing-edit-available:root.bypass;
            profile-names:["Synthetic profile"];profile-ids:["one"];
            scalars:[{text:"0",interactive:true}];
            retry-readback=>{root.recovery=false;}
            close=>{root.dismiss-requested();}
        }
        after:=Button{x:0px;y:780px;width:200px;height:40px;text:"After modal";}
    }
    export component ChoiceKeyboardHarness inherits Window {
        width:400px;height:400px;
        out property <bool> focused:combo.has-focus;
        in-out property <int> bubbled;
        public function focus-choice(){combo.focus();}
        route:=FocusScope {
            width:parent.width;height:parent.height;
            key-pressed(event)=>{if event.text==Key.Return {root.bubbled+=1;return accept;}reject}
            combo:=AnimatedComboBox{x:20px;y:20px;width:300px;model:["First","Second"];}
        }
    }
}

#[test]
fn transition_pending_row_focus_consumes_local_shortcuts_until_the_new_owner_arrives() {
    use std::{cell::RefCell, rc::Rc};
    super::platform();
    let view = PendingOverviewHarness::new().unwrap();
    view.set_rows(slint::ModelRc::new(slint::VecModel::from(
        (0..100)
            .map(|index| PlaylistRow {
                token: format!("row-{index}").into(),
                name: format!("Synthetic {index}").into(),
                ready: true,
                ..Default::default()
            })
            .collect::<Vec<_>>(),
    )));
    let actions = Rc::new(RefCell::new(Vec::new()));
    let output = actions.clone();
    view.on_action(move |action, token, scope, display| {
        output.borrow_mut().push((
            action,
            token.to_string(),
            scope.to_string(),
            display.to_string(),
        ))
    });
    super::render(&view);
    for chord in ["p", "q", "l", "s"] {
        view.invoke_focus_row(0);
        super::render(&view);
        assert_eq!(view.get_focused(), 0);
        assert!(!view.get_pending());
        assert!(
            action_focused(&view, "Open Synthetic 0"),
            "original row must own actual focus"
        );
        view.set_checks_ready(false);
        view.invoke_focus_check(1);
        assert!(
            view.get_pending(),
            "requested row focus must still await its acknowledgment"
        );
        assert_eq!(
            view.get_focused(),
            0,
            "the old row remains projected during transfer"
        );
        use slint::platform::{Key, WindowEvent};
        view.window().dispatch_event(WindowEvent::KeyPressed {
            text: Key::Control.into(),
        });
        // Deliver before the timer/layout acknowledgment, then settle normally.
        super::key(&view, chord);
        view.window().dispatch_event(WindowEvent::KeyReleased {
            text: Key::Control.into(),
        });
        assert!(
            actions.borrow().is_empty(),
            "Ctrl+{chord} acted on the old row: {:?}",
            actions.borrow()
        );
        assert_eq!(
            view.get_fallback(),
            0,
            "pending Ctrl+P must not become global Pause"
        );
        assert!(
            view.get_pending(),
            "selection readiness still prevents focus acknowledgment"
        );
        view.set_checks_ready(true);
        super::render(&view);
        assert!(!view.get_pending());
        assert_eq!(view.get_focused(), 1);
        assert!(
            action_focused(&view, "Select Synthetic 1"),
            "new row must own actual focus after acknowledgment"
        );
    }
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed {
            text: slint::platform::Key::Control.into(),
        });
    super::key(&view, "p");
    view.window()
        .dispatch_event(slint::platform::WindowEvent::KeyReleased {
            text: slint::platform::Key::Control.into(),
        });
    assert_eq!(
        &*actions.borrow(),
        &[(1, "row-1".into(), "scope-one".into(), "display-one".into())],
        "fresh action uses the acknowledged row"
    );
    view.hide().unwrap();
}

#[test]
fn transition_focused_recovery_retirement_returns_to_visible_close_without_stealing_focus() {
    super::platform();
    let view = EqKeyboardHarness::new().unwrap();
    for activate in [false, true] {
        view.set_ready(false);
        view.set_recovery(true);
        super::render(&view);
        view.invoke_open();
        super::key(&view, slint::platform::Key::Tab);
        assert!(action_focused(&view, "Retry settings readback"));
        if activate {
            super::key(&view, slint::platform::Key::Return);
        } else {
            view.set_recovery(false);
            super::render(&view);
        }
        assert!(
            action_focused(&view, "Close equalizer"),
            "retired recovery must transfer actual focus to Close: activated={activate}"
        );
        for _ in 0..2 {
            shift_tab(&view);
            assert!(action_focused(&view, "Close equalizer"));
            assert!(!view.get_outside_focused());
            super::key(&view, slint::platform::Key::Tab);
            assert!(action_focused(&view, "Close equalizer"));
            assert!(!view.get_outside_focused());
        }
    }
    // A retirement unrelated to the focused profile must not retarget focus.
    view.set_ready(true);
    view.set_recovery(true);
    super::render(&view);
    view.invoke_open();
    super::key(&view, slint::platform::Key::Tab);
    assert!(action_focused(&view, "EQ profile"));
    view.set_recovery(false);
    super::render(&view);
    assert!(action_focused(&view, "EQ profile"));
    view.hide().unwrap();
}

#[test]
fn main_row_shortcut_precedes_global_pause_and_settings_keeps_pause() {
    std::thread::Builder::new()
        .stack_size(4 * 1024 * 1024)
        .spawn(|| {
            use std::{cell::Cell, rc::Rc};
            super::platform();
            let view = MainWindow::new().unwrap();
            view.set_ready(true);
            view.set_section(1);
            view.set_collections_available(true);
            view.set_playlist_revision("revision-one".into());
            view.set_playlist_total(1);
            view.set_playlist_rows(slint::ModelRc::new(slint::VecModel::from(vec![
                PlaylistRow {
                    token: "playlist-one".into(),
                    name: "Synthetic playlist".into(),
                    ready: true,
                    ..Default::default()
                },
            ])));
            view.set_transport_stoppable(true);
            let pauses = Rc::new(Cell::new(0));
            let count = pauses.clone();
            view.on_pause(move || count.set(count.get() + 1));
            let plays = Rc::new(Cell::new(0));
            let count = plays.clone();
            view.on_playlist_action(move |action, token, revision, bulk| {
                assert_eq!(action, PlaylistAction::Play);
                assert_eq!(token, "playlist-one");
                assert_eq!(revision, "revision-one");
                assert!(!bulk);
                count.set(count.get() + 1);
            });
            view.window().set_size(slint::LogicalSize::new(1280., 800.));
            super::render(&view);
            view.invoke_restore_playlist_focus(0, "playlist-one".into());
            super::render(&view);
            let control_p = || {
                use slint::platform::{Key, WindowEvent};
                view.window().dispatch_event(WindowEvent::KeyPressed {
                    text: Key::Control.into(),
                });
                super::key(&view, "p");
                view.window().dispatch_event(WindowEvent::KeyReleased {
                    text: Key::Control.into(),
                });
            };
            control_p();
            assert_eq!(
                plays.get(),
                1,
                "focused playlist Ctrl+P must retain its Play action"
            );
            assert_eq!(
                pauses.get(),
                0,
                "focused row shortcut must not also pause transport"
            );
            view.set_section(2);
            view.invoke_choose_settings_category(2);
            super::render(&view);
            view.invoke_focus_settings_field(0);
            super::render(&view);
            control_p();
            assert_eq!(pauses.get(), 1, "Settings retains global Pause");
            view.set_closing(true);
            control_p();
            assert_eq!(pauses.get(), 1, "closing rejects Pause");
            view.hide().unwrap();
        })
        .unwrap()
        .join()
        .unwrap();
}

fn shift_tab(view: &impl ComponentHandle) {
    use slint::platform::{Key, WindowEvent};
    view.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Shift.into(),
    });
    super::key(view, Key::Tab);
    view.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Shift.into(),
    });
}

fn action_focused(view: &impl ComponentHandle, label: &str) -> bool {
    use slint::private_unstable_api::re_exports::{
        AccessibleStringProperty as Property, FocusScope, ItemRc, WindowInner,
    };
    let mut tree = vec![ItemRc::new_root(
        WindowInner::from_pub(view.window()).component(),
    )];
    let mut pending = Vec::new();
    while let Some(item) = tree.pop() {
        if item.is_visible()
            && item.is_accessible()
            && item.accessible_string_property(Property::Label).as_deref() == Some(label)
        {
            pending.push(item);
            break;
        }
        let mut child = item.first_child();
        while let Some(item) = child {
            child = item.next_sibling();
            tree.push(item);
        }
    }
    while let Some(item) = pending.pop() {
        if item
            .clone()
            .downcast::<FocusScope>()
            .is_some_and(|scope| scope.as_pin_ref().has_focus())
        {
            return true;
        }
        let mut child = item.first_child();
        while let Some(item) = child {
            child = item.next_sibling();
            pending.push(item);
        }
    }
    false
}

#[test]
fn eq_initial_reverse_tab_and_disabled_or_recovery_boundaries_stay_inside() {
    super::platform();
    let view = EqKeyboardHarness::new().unwrap();
    for (ready, recovery, bypass) in [
        (true, false, true),
        (true, false, false),
        (false, false, false),
        (false, true, false),
    ] {
        view.set_ready(ready);
        view.set_recovery(recovery);
        view.set_bypass(bypass);
        super::render(&view);
        view.invoke_open();
        shift_tab(&view);
        assert!(
            !view.get_outside_focused(),
            "initial reverse Tab escaped: ready={ready} recovery={recovery} bypass={bypass}"
        );
        assert!(
            action_focused(&view, "Close equalizer"),
            "initial reverse Tab reaches Close"
        );
        // Both directions repeatedly cross the first/last boundary, including
        // the Close-only state and the recovery action before Close.
        for _ in 0..3 {
            super::key(&view, slint::platform::Key::Tab);
            assert!(!view.get_outside_focused(), "forward boundary escaped");
            let first = if ready {
                if bypass {
                    "Disable all optional EQ and ReplayGain processing"
                } else {
                    "EQ profile"
                }
            } else if recovery {
                "Retry settings readback"
            } else {
                "Close equalizer"
            };
            assert!(
                action_focused(&view, first),
                "forward boundary must focus enabled entry {first}"
            );
            shift_tab(&view);
            assert!(!view.get_outside_focused(), "reverse boundary escaped");
            assert!(
                action_focused(&view, "Close equalizer"),
                "reverse entry boundary reaches Close"
            );
        }
    }
    view.hide().unwrap();
}

#[test]
fn eq_footer_stays_fixed_and_retired_body_hands_wheel_to_underlying_view() {
    use slint::platform::{PointerEventButton, WindowEvent};
    use slint::{LogicalPosition, LogicalSize};
    use std::{cell::Cell, rc::Rc};

    super::platform();
    let view = EqKeyboardHarness::new().unwrap();
    view.set_compact(true);
    view.set_ready(true);
    view.window().set_size(LogicalSize::new(624., 441.));
    let close_count = Rc::new(Cell::new(0));
    let calls = close_count.clone();
    view.on_dismiss_requested(move || calls.set(calls.get() + 1));
    super::render(&view);
    let close_bounds = || {
        let button = super::item(&view, "Close equalizer");
        let rect = button.geometry();
        let top = button.map_to_window(rect.origin).y;
        (top, top + rect.size.height)
    };
    let fixed = close_bounds();
    assert!(fixed.0 >= view.get_viewport_bottom() && fixed.1 <= view.get_panel_bottom());
    assert!(fixed.1 > fixed.0);
    let initial_graph_y = view.get_graph_y();
    // The scrollbar's wheel input updates synchronously on the fixed test clock.
    let wheel = |x, y| {
        view.window().dispatch_event(WindowEvent::PointerScrolled {
            position: LogicalPosition::new(x, y),
            delta_x: 0.,
            delta_y: -100.,
        });
        super::render(&view);
    };
    wheel(view.get_panel_right() - 5., 90.);
    let scrolled_graph_y = view.get_graph_y();
    assert!(scrolled_graph_y < initial_graph_y);
    assert_eq!(close_bounds(), fixed);
    wheel(310., (fixed.0 + fixed.1) / 2.);
    assert_eq!(view.get_underlying_wheels(), 0, "live footer absorbs wheel");
    assert_eq!(view.get_graph_y(), scrolled_graph_y);

    view.set_presented(false);
    wheel(100., 90.);
    assert_eq!(view.get_underlying_wheels(), 1, "retired body yields wheel");
    assert_eq!(
        view.get_graph_y(),
        scrolled_graph_y,
        "fade retains the scroll position"
    );
    assert_eq!(close_bounds(), fixed);
    super::activate(&view, "Close equalizer");
    assert_eq!(
        close_count.get(),
        0,
        "retired footer rejects accessible activation"
    );

    view.set_presented(true);
    super::render(&view);
    assert_eq!(
        view.get_graph_y(),
        scrolled_graph_y,
        "reopen restores the scroll position"
    );
    let close = LogicalPosition::new(310., (fixed.0 + fixed.1) / 2.);
    view.window().dispatch_event(WindowEvent::PointerPressed {
        position: close,
        button: PointerEventButton::Left,
    });
    view.window().dispatch_event(WindowEvent::PointerReleased {
        position: close,
        button: PointerEventButton::Left,
    });
    assert_eq!(close_count.get(), 1);
    view.hide().unwrap();
}

#[test]
fn closing_equalizer_under_recovery_preserves_the_focused_recovery_action() {
    std::thread::Builder::new()
        .stack_size(4 * 1024 * 1024)
        .spawn(|| {
            use slint::platform::Key;

            super::platform();
            let view = MainWindow::new().unwrap();
            view.set_ready(true);
            view.set_motion_speed_index(3);
            view.set_eq_visible(true);
            super::render(&view);
            super::key(&view, Key::Tab);
            assert!(action_focused(&view, "Close equalizer"));

            view.set_collection_recovery_available(true);
            view.set_collection_recovery_notice("Synthetic recovery notice".into());
            super::render(&view);
            super::key(&view, Key::Tab);
            assert!(action_focused(&view, "Retry cleanup"));

            view.set_eq_visible(false);
            super::render(&view);
            assert!(action_focused(&view, "Retry cleanup"));
            super::key(&view, Key::Escape);
            assert!(!view.get_collection_recovery_visible());
            view.hide().unwrap();
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn selector_enter_opens_once_without_bubbling_to_parent_action() {
    super::platform();
    let view = ChoiceKeyboardHarness::new().unwrap();
    super::render(&view);
    view.invoke_focus_choice();
    super::key(&view, slint::platform::Key::Return);
    assert_eq!(
        view.get_bubbled(),
        0,
        "opening Enter also reached the parent action"
    );
    assert_eq!(
        slint::private_unstable_api::re_exports::WindowInner::from_pub(view.window())
            .active_popups()
            .len(),
        1
    );
    super::key(&view, slint::platform::Key::Escape);
    assert!(
        view.get_focused(),
        "popup dismissal restores selector focus"
    );
    view.hide().unwrap();
}
