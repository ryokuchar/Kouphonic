// GPL-3.0-only. Original generated popup owners; no native window or playback.
use super::*;
use slint::ModelRc;
use slint::private_unstable_api::re_exports::{
    AccessibilityAction as Action, AccessibleStringProperty as Property, ItemRc, WindowInner,
};

slint::slint! {
    export { PopupPolicy } from "../../src/popup_motion.slint";
    import { AnimatedComboBox } from "../../src/animated_combo.slint";
    import { MovementSelector } from "../../src/movement_selector.slint";
    import { FormatSelector } from "../../src/format_selector.slint";
    import { ChoiceInput } from "../../src/choice_input.slint";
    import { PopupLayout } from "../../src/popup_style.slint";
    import { AdaptiveButton } from "../../src/adaptive_button.slint";
    export component SelectorProbe inherits Window {
        preferred-width:420px;preferred-height:650px;min-width:0px;min-height:0px;
        init => { PopupLayout.client-width = root.width; PopupLayout.client-height = root.height; }
        changed width => { PopupLayout.client-width = root.width; }
        changed height => { PopupLayout.client-height = root.height; }
        in-out property <bool> available:true;
        in-out property <[string]> options:["First", "Second 音楽", "Third"];
        in-out property <int> movement-index;
        in-out property <int> format-index;
        in-out property <int> combo-index <=> combo.current-index;
        in-out property <length> combo-y: 12px;
        in-out property <length> combo-width: 350px;
        in-out property <length> extra-page-height;
        in-out property <length> text-size: 14px;
        default-font-size: root.text-size;
        out property <bool> combo-focused: combo.has-focus;
        out property <length> combo-top: combo.absolute-position.y;
        out property <length> combo-height: combo.height;
        out property <length> page-y: page.content-y;
        callback chosen(int,string);
        callback background-clicked;
        page := Flickable {
            width: parent.width; height: parent.height;
            content-width: self.width; content-height: self.height + root.extra-page-height;
            combo := AnimatedComboBox {
                x: 12px; y: root.combo-y; width: root.combo-width;
                enabled: root.available; model: root.options; accessible-label: "Dynamic choices";
                page-scroll-y <=> page.content-y; page-scroll-min: page.height - page.content-height;
                selected(value) => { root.chosen(0,value); }
            }
        }
        movement:=MovementSelector {x:12px;y:64px;width:350px;enabled:root.available;current-index:root.movement-index;requested(index)=>{root.chosen(1,"" + index);}}
        format:=FormatSelector {x:12px;y:116px;width:350px;enabled:root.available;current-index:root.format-index;requested(index)=>{root.chosen(2,"" + index);}}
        background := AdaptiveButton { x: 370px; y: 8px; width: 40px; label: "A"; clicked => { root.background-clicked(); } }
        input:=ChoiceInput {enabled:root.available;model:root.options;selected(value)=>{root.chosen(3,value);}}
        public function select(index:int){input.select(index);}
        public function open(which:int){if which==0 {combo.show-choices();} else if which==1 {movement.show-choices();} else {format.show-choices();}}
        public function dismiss(which:int){if which==0 {combo.close-choices();} else if which==1 {movement.close-choices();} else {format.close-choices();}}
        public function focus-owner(which:int){if which==0 {combo.focus();} else if which==1 {movement.focus-control();} else {format.focus-control();}}
        public function focus-background() { background.focus(); }
        public function scroll-page(y: length) { page.content-y = y; }
    }
}

fn popup_item(view: &impl ComponentHandle, label: &str) -> ItemRc {
    find_popup_item(view, label).unwrap_or_else(|| panic!("popup item {label}"))
}

fn find_popup_item(view: &impl ComponentHandle, label: &str) -> Option<ItemRc> {
    let inner = WindowInner::from_pub(view.window());
    assert_eq!(inner.active_popups().len(), 1);
    let mut pending = vec![ItemRc::new_root(inner.active_popups()[0].component.clone())];
    while let Some(item) = pending.pop() {
        if item.is_accessible()
            && item.accessible_string_property(Property::Label).as_deref() == Some(label)
        {
            return Some(item);
        }
        let mut child = item.first_child();
        while let Some(item) = child {
            child = item.next_sibling();
            pending.push(item);
        }
    }
    None
}

#[test]
fn popup_lifecycle_cached_items_cannot_act_after_close_or_close_a_successor() {
    platform();
    let view = SelectorProbe::new().unwrap();
    view.global::<PopupPolicy>().set_speed(3);
    render(&view);
    let chosen = Rc::new(RefCell::new(Vec::new()));
    let captured = chosen.clone();
    view.on_chosen(move |kind, value| captured.borrow_mut().push((kind, value)));
    for (which, label) in [(0, "Second 音楽"), (1, "Fast"), (2, "PCM16")] {
        view.invoke_open(which);
        render(&view);
        let old = popup_item(&view, label);
        // An accessibility provider may retain the popup tree as well as an
        // option item. Keeping both exercises callbacks with a live parent.
        let old_tree = WindowInner::from_pub(view.window()).active_popups()[0]
            .component
            .clone();
        view.invoke_dismiss(which);
        render(&view);
        let before = chosen.borrow().len();
        assert_eq!(
            old.accessible_string_property(Property::Enabled).as_deref(),
            Some("false")
        );
        old.accessible_action(&Action::Default);
        assert_eq!(chosen.borrow().len(), before, "closed item: {which}");
        view.invoke_open(which);
        render(&view);
        let current = popup_item(&view, label);
        assert_eq!(
            old.accessible_string_property(Property::Enabled).as_deref(),
            Some("false")
        );
        assert_eq!(
            current
                .accessible_string_property(Property::Enabled)
                .as_deref(),
            Some("true")
        );
        old.accessible_action(&Action::Default);
        assert_eq!(chosen.borrow().len(), before, "retired opening: {which}");
        assert_eq!(
            WindowInner::from_pub(view.window()).active_popups().len(),
            1
        );
        current.accessible_action(&Action::Default);
        assert_eq!(chosen.borrow().len(), before + 1, "current choice: {which}");
        render(&view);
        assert!(
            WindowInner::from_pub(view.window())
                .active_popups()
                .is_empty()
        );
        drop(old_tree);
    }
    view.hide().unwrap();
}

#[test]
fn popup_lifecycle_synchronous_owner_reopen_survives_the_preceding_choice() {
    platform();
    let view = SelectorProbe::new().unwrap();
    view.global::<PopupPolicy>().set_speed(3);
    render(&view);
    let count = Rc::new(Cell::new(0));
    let captured = count.clone();
    let weak = view.as_weak();
    view.on_chosen(move |which, _| {
        captured.set(captured.get() + 1);
        let view = weak.upgrade().unwrap();
        if which == 0 {
            view.set_options(
                Rc::new(slint::VecModel::from(vec![
                    "Successor".into(),
                    "Second 音楽".into(),
                    "Third".into(),
                ]))
                .into(),
            );
        }
        view.invoke_dismiss(which);
        view.invoke_open(which);
    });
    for (which, label) in [(0, "Second 音楽"), (1, "Fast"), (2, "PCM16")] {
        view.invoke_open(which);
        render(&view);
        let original = popup_item(&view, label);
        let before = count.get();
        original.accessible_action(&Action::Default);
        render(&view);
        assert_eq!(count.get(), before + 1);
        let successor = popup_item(&view, label);
        assert_eq!(
            successor
                .accessible_string_property(Property::Enabled)
                .as_deref(),
            Some("true")
        );
        view.invoke_dismiss(which);
        render(&view);
    }
    view.hide().unwrap();
}

#[test]
fn popup_lifecycle_model_change_and_disable_retire_only_the_current_popup() {
    platform();
    let view = SelectorProbe::new().unwrap();
    view.global::<PopupPolicy>().set_speed(3);
    render(&view);
    view.invoke_open(0);
    render(&view);
    let old = popup_item(&view, "Second 音楽");
    let old_tree = WindowInner::from_pub(view.window()).active_popups()[0]
        .component
        .clone();
    let count = Rc::new(Cell::new(0));
    let captured = count.clone();
    view.on_chosen(move |_, _| captured.set(captured.get() + 1));
    view.set_options(
        Rc::new(slint::VecModel::from(vec![
            "Replacement".into(),
            "Second 音楽".into(),
        ]))
        .into(),
    );
    old.accessible_action(&Action::Default);
    assert_eq!(count.get(), 0, "the old option rejects accessible activation");
    key(&view, slint::platform::Key::DownArrow);
    assert_eq!(
        count.get(),
        0,
        "replacement invalidates actions before deferred close"
    );
    render(&view);
    assert!(
        WindowInner::from_pub(view.window())
            .active_popups()
            .is_empty()
    );
    view.invoke_open(0);
    render(&view);
    old.accessible_action(&Action::Default);
    assert_eq!(
        WindowInner::from_pub(view.window()).active_popups().len(),
        1
    );
    drop(old_tree);
    for which in 0..3 {
        view.set_available(true);
        render(&view);
        view.invoke_open(which);
        render(&view);
        view.set_available(false);
        render(&view);
        assert!(
            WindowInner::from_pub(view.window())
                .active_popups()
                .is_empty()
        );
        assert_eq!(view.global::<PopupPolicy>().get_open_count(), 0);
    }
    view.hide().unwrap();
}

#[test]
fn popup_lifecycle_keyboard_choices_escape_and_return_focus_keep_the_owner() {
    platform();
    let view = SelectorProbe::new().unwrap();
    view.global::<PopupPolicy>().set_speed(3);
    render(&view);
    let chosen = Rc::new(RefCell::new(Vec::new()));
    let captured = chosen.clone();
    let weak = view.as_weak();
    view.on_chosen(move |which, value| {
        let view = weak.upgrade().unwrap();
        if which == 1 {
            view.set_movement_index(value.parse().unwrap());
        }
        if which == 2 {
            view.set_format_index(value.parse().unwrap());
        }
        captured.borrow_mut().push((which, value.to_string()));
    });
    for (which, down, up) in [(0, "Second 音楽", "First"), (1, "1", "0"), (2, "1", "0")] {
        view.invoke_focus_owner(which);
        render(&view);
        let original_focus = WindowInner::from_pub(view.window())
            .focus_item
            .borrow()
            .upgrade();
        assert!(original_focus.is_some());
        view.invoke_open(which);
        render(&view);
        key(&view, slint::platform::Key::DownArrow);
        assert_eq!(chosen.borrow().last(), Some(&(which, down.to_string())));
        key(&view, slint::platform::Key::Escape);
        render(&view);
        assert!(
            WindowInner::from_pub(view.window())
                .active_popups()
                .is_empty()
        );
        assert_eq!(
            WindowInner::from_pub(view.window())
                .focus_item
                .borrow()
                .upgrade(),
            original_focus
        );
        key(&view, slint::platform::Key::UpArrow);
        assert_eq!(chosen.borrow().last(), Some(&(which, up.to_string())));
    }
    view.hide().unwrap();
}

#[test]
fn dropdown_matches_button_and_uses_the_opening_height_for_its_scrollbar() {
    use slint::platform::{Key, WindowEvent};
    platform();
    let view = SelectorProbe::new().unwrap();
    view.global::<PopupPolicy>().set_speed(3);
    view.set_options(ModelRc::new(slint::VecModel::from(
        (0..24).map(|index| format!("Option {index}").into()).collect::<Vec<_>>(),
    )));
    render(&view);
    view.invoke_open(0);
    render(&view);

    let list = popup_item(&view, "Dynamic choices");
    let before = rect(&list);
    assert!(find_popup_item(&view, "Close choices").is_none());
    assert_eq!((before.0, before.1, before.2), (12., 12. + view.get_combo_height(), 350.));
    let first = popup_item(&view, "Option 0");
    let first_before = rect(&first);
    assert!(before.3 > 7. * first_before.3);
    view.window().dispatch_event(WindowEvent::PointerScrolled {
        position: slint::LogicalPosition::new(first_before.0 + 4., first_before.1 + 4.),
        delta_x: 0.,
        delta_y: -140.,
    });
    render(&view);
    assert!(rect(&first).1 < first_before.1);
    assert_eq!(rect(&list), before);
    key(&view, Key::Home);
    let bar_x = before.0 + before.2 - 7.;
    let origin = slint::LogicalPosition::new(bar_x, before.1 + 10.);
    let end = slint::LogicalPosition::new(bar_x, before.1 + before.3 - 3.);
    let button = slint::platform::PointerEventButton::Left;
    view.window().dispatch_event(WindowEvent::PointerMoved { position: origin });
    view.window().dispatch_event(WindowEvent::PointerPressed { position: origin, button });
    view.window().dispatch_event(WindowEvent::PointerMoved { position: end });
    view.window().dispatch_event(WindowEvent::PointerReleased { position: end, button });
    render(&view);
    let last = rect(&popup_item(&view, "Option 23"));
    assert!(last.1 + last.3 <= before.1 + before.3);
    assert!(last.1 > before.1);
    view.window().set_size(slint::LogicalSize::new(624., 940.));
    render(&view);
    assert_eq!(rect(&list), before);
    key(&view, Key::Escape);
    assert!(view.get_combo_focused());
}

#[test]
fn dropdown_opens_above_at_the_end_and_consumes_outside_click() {
    use slint::platform::{Key, WindowEvent};
    platform();
    let view = SelectorProbe::new().unwrap();
    view.global::<PopupPolicy>().set_speed(3);
    view.window().set_size(slint::LogicalSize::new(420., 220.));
    view.set_combo_y(158.);
    view.set_text_size(32.);
    view.set_options(ModelRc::new(slint::VecModel::from(
        (0..24).map(|index| format!("Option {index}").into()).collect::<Vec<_>>(),
    )));
    let clicks = Rc::new(Cell::new(0));
    let sink = clicks.clone();
    view.on_background_clicked(move || sink.set(sink.get() + 1));
    render(&view);
    view.invoke_focus_background();
    view.invoke_open(0);
    render(&view);

    let list = popup_item(&view, "Dynamic choices");
    let list_rect = rect(&list);
    assert_eq!((list_rect.0, list_rect.2), (12., 350.));
    assert_eq!(list_rect.1 + list_rect.3, view.get_combo_top());
    let first = popup_item(&view, "Option 0");
    let first_y = rect(&first).1;
    key(&view, Key::PageDown);
    render(&view);
    assert!(rect(&first).1 < first_y);
    assert_eq!(rect(&list), list_rect);
    key(&view, Key::Return);
    render(&view);
    assert!(WindowInner::from_pub(view.window()).active_popups().is_empty());
    assert!(view.get_combo_focused());
    view.invoke_open(0);
    render(&view);
    key(&view, Key::Escape);
    render(&view);
    assert!(view.get_combo_focused(), "restore the selector even if focus started elsewhere");

    view.invoke_open(0);
    render(&view);
    let position = slint::LogicalPosition::new(390., 20.);
    let button = slint::platform::PointerEventButton::Left;
    view.window().dispatch_event(WindowEvent::PointerPressed { position, button });
    view.window().dispatch_event(WindowEvent::PointerReleased { position, button });
    render(&view);
    assert!(WindowInner::from_pub(view.window()).active_popups().is_empty());
    assert!(view.get_combo_focused());
    assert_eq!(clicks.get(), 0);
    view.hide().unwrap();
}

#[test]
fn dropdown_stays_below_a_scrollable_page_anchor_and_moves_with_the_page() {
    use slint::platform::WindowEvent;
    platform();
    let view = SelectorProbe::new().unwrap();
    view.global::<PopupPolicy>().set_speed(3);
    view.window().set_size(slint::LogicalSize::new(420., 260.));
    view.set_combo_y(180.);
    view.set_extra_page_height(500.);
    render(&view);
    view.invoke_open(0);
    render(&view);

    let list = popup_item(&view, "Dynamic choices");
    let before = rect(&list);
    assert_eq!(before.1, view.get_combo_top() + view.get_combo_height());
    let last = popup_item(&view, "Third");
    assert!(rect(&last).1 + rect(&last).3 > 260.);
    view.window().dispatch_event(WindowEvent::PointerScrolled {
        position: slint::LogicalPosition::new(395., 180.),
        delta_x: 0.,
        delta_y: -500.,
    });
    render(&view);
    let after = rect(&list);
    assert!(view.get_page_y() < 0.);
    assert_eq!(after.1, before.1 + view.get_page_y());
    assert_eq!(after.1 + after.3, 260.);
    assert!(after.3 > before.3);
    let last_rect = rect(&last);
    assert!(last_rect.1 + last_rect.3 <= after.1 + after.3);
    let chosen = Rc::new(RefCell::new(None));
    let sink = chosen.clone();
    view.on_chosen(move |_, value| { sink.replace(Some(value)); });
    let position = slint::LogicalPosition::new(last_rect.0 + 8., last_rect.1 + 8.);
    let button = slint::platform::PointerEventButton::Left;
    view.window().dispatch_event(WindowEvent::PointerPressed { position, button });
    view.window().dispatch_event(WindowEvent::PointerReleased { position, button });
    render(&view);
    assert_eq!(chosen.borrow().as_deref(), Some("Third"));
    assert!(view.get_combo_focused());
}

#[test]
fn dropdown_wraps_unicode_labels_and_reveals_a_selection_with_variable_row_heights() {
    use slint::platform::Key;
    platform();
    let view = SelectorProbe::new().unwrap();
    view.global::<PopupPolicy>().set_speed(3);
    view.window().set_size(slint::LogicalSize::new(420., 300.));
    view.set_combo_width(148.);
    view.set_text_size(24.);
    let long = "Long EQ profile name 日本語と音楽 with more words to wrap";
    view.set_options(ModelRc::new(slint::VecModel::from(
        ["First", long, "Third", "Fourth", "Fifth", "Sixth", "Last"]
            .map(slint::SharedString::from).to_vec(),
    )));
    render(&view);
    view.set_combo_index(6);
    view.invoke_open(0);
    render(&view);

    let list = rect(&popup_item(&view, "Dynamic choices"));
    let last = rect(&popup_item(&view, "Last"));
    assert!(last.1 >= list.1 && last.1 + last.3 <= list.1 + list.3);
    key(&view, Key::Home);
    render(&view);
    let first = rect(&popup_item(&view, "First"));
    let wrapped = rect(&popup_item(&view, long));
    assert_eq!(list.2, 148.);
    assert_eq!(first.1 + first.3, wrapped.1);
    assert!(wrapped.3 > first.3, "long labels have room to wrap");
    assert!(wrapped.1 + wrapped.3 <= list.1 + list.3);
}

#[test]
fn dropdown_fully_scrolled_offscreen_releases_input() {
    platform();
    let view = SelectorProbe::new().unwrap();
    view.global::<PopupPolicy>().set_speed(3);
    view.set_extra_page_height(500.);
    view.set_combo_y(24.);
    render(&view);
    view.invoke_open(0);
    render(&view);
    let row = popup_item(&view, "First");
    view.invoke_scroll_page(-500.);
    render(&view);
    assert!(WindowInner::from_pub(view.window()).active_popups().is_empty());
    assert_eq!(row.accessible_string_property(Property::Enabled).as_deref(), Some("false"));
}

#[test]
fn dropdown_tab_continues_focus_in_settings() {
    use slint::platform::{Key, WindowEvent};
    notice_window(|view| {
        view.invoke_choose_settings_category(2);
        render(view);
        let theme = accessible(view, "Color theme");
        theme.accessible_action(&Action::Default);
        render(view);
        assert_eq!(WindowInner::from_pub(view.window()).active_popups().len(), 1);
        key(view, Key::Tab);
        render(view);
        assert!(WindowInner::from_pub(view.window()).active_popups().is_empty());
        assert_eq!(view.get_settings_focused_field(), 0);

        theme.accessible_action(&Action::Default);
        render(view);
        view.window().dispatch_event(WindowEvent::KeyPressed { text: Key::Shift.into() });
        key(view, Key::Tab);
        view.window().dispatch_event(WindowEvent::KeyReleased { text: Key::Shift.into() });
        render(view);
        assert!(WindowInner::from_pub(view.window()).active_popups().is_empty());
        assert_eq!(view.get_settings_focused_field(), -1);
        assert!(view.get_settings_focused_category() >= 0);
    });
}

#[test]
fn dropdown_retires_when_its_settings_category_is_hidden() {
    notice_window(|view| {
        for (category, label) in [(0, "Artist application field"), (3, "Interface movement")] {
            view.invoke_choose_settings_category(category);
            view.set_field_role_names(ModelRc::new(slint::VecModel::from(vec!["First".into(), "Second".into()])));
            render(view);
            let anchor = accessible(view, label);
            anchor.accessible_action(&Action::Default);
            render(view);
            assert_eq!(WindowInner::from_pub(view.window()).active_popups().len(), 1, "{label}");

            view.invoke_choose_settings_category(5);
            render(view);
            assert!(WindowInner::from_pub(view.window()).active_popups().is_empty(), "{label}");
            assert_eq!(anchor.accessible_string_property(Property::Enabled).as_deref(), Some("false"));
            anchor.accessible_action(&Action::Default);
            assert!(WindowInner::from_pub(view.window()).active_popups().is_empty(), "{label}");
        }
    });
}

#[test]
fn popup_lifecycle_coalesced_reopen_animates_once_and_repeated_open_stays_settled() {
    let time = platform();
    let view = SelectorProbe::new().unwrap();
    render(&view);
    for which in 0..3 {
        view.invoke_open(which);
        render(&view);
        assert!(
            view.window().has_active_animations(),
            "first opening {which}"
        );
        time.set(time.get() + Duration::from_millis(300));
        render(&view);
        assert!(!view.window().has_active_animations());
        view.invoke_open(which);
        render(&view);
        assert!(
            !view.window().has_active_animations(),
            "idempotent open {which}"
        );
        view.invoke_dismiss(which);
        view.invoke_open(which);
        render(&view);
        assert!(
            view.window().has_active_animations(),
            "coalesced reopening {which}"
        );
        assert_eq!(view.global::<PopupPolicy>().get_open_count(), 1);
        time.set(time.get() + Duration::from_millis(300));
        render(&view);
        assert!(!view.window().has_active_animations());
        view.invoke_dismiss(which);
        render(&view);
        assert_eq!(view.global::<PopupPolicy>().get_open_count(), 0);
    }
    view.hide().unwrap();
}

#[test]
fn popup_lifecycle_backend_close_and_focus_changes_keep_actual_open_state() {
    platform();
    let view = SelectorProbe::new().unwrap();
    view.global::<PopupPolicy>().set_speed(3);
    render(&view);
    for which in 0..3 {
        view.invoke_open(which);
        render(&view);
        // The real toolkit outside-click/parent-hide close path owns retirement.
        WindowInner::from_pub(view.window()).close_all_popups();
        render(&view);
        assert_eq!(
            view.global::<PopupPolicy>().get_open_count(),
            0,
            "closed: {which}"
        );
        view.invoke_open(which);
        render(&view);
        assert_eq!(
            WindowInner::from_pub(view.window()).active_popups().len(),
            1
        );
        assert_eq!(view.global::<PopupPolicy>().get_open_count(), 1);
        view.invoke_dismiss(which);
        render(&view);
    }
    view.hide().unwrap();
}

#[test]
fn popup_lifecycle_empty_or_out_of_range_choices_emit_no_selection() {
    platform();
    let view = SelectorProbe::new().unwrap();
    let count = Rc::new(Cell::new(0));
    let captured = count.clone();
    view.on_chosen(move |_, _| captured.set(captured.get() + 1));
    view.invoke_select(-1);
    view.invoke_select(3);
    assert_eq!(count.get(), 0);
    view.invoke_select(1);
    assert_eq!(count.get(), 1);
    view.set_options(ModelRc::default());
    render(&view);
    view.invoke_select(0);
    view.invoke_select(-1);
    assert_eq!(count.get(), 1);
    view.hide().unwrap();
}

#[test]
fn popup_lifecycle_repeated_open_preserves_the_original_tree_and_releases_on_close() {
    platform();
    let view = SelectorProbe::new().unwrap();
    view.global::<PopupPolicy>().set_speed(3);
    render(&view);
    for which in 0..3 {
        view.invoke_open(which);
        render(&view);
        let first = ItemRc::new_root(
            WindowInner::from_pub(view.window()).active_popups()[0]
                .component
                .clone(),
        )
        .downgrade();
        for _ in 0..4 {
            view.invoke_open(which);
            render(&view);
            let current = ItemRc::new_root(
                WindowInner::from_pub(view.window()).active_popups()[0]
                    .component
                    .clone(),
            );
            assert_eq!(
                first.upgrade().as_ref(),
                Some(&current),
                "repeated open: {which}"
            );
        }
        view.invoke_dismiss(which);
        render(&view);
        assert!(first.upgrade().is_none(), "retired tree: {which}");
    }
    view.hide().unwrap();
}

#[test]
fn popup_lifecycle_retired_motion_callbacks_cannot_restart_or_publish() {
    std::thread::Builder::new()
        .stack_size(4 * 1024 * 1024)
        .spawn(|| {
            platform();
            let view = MainWindow::new().unwrap();
            view.set_motion_speed_index(3);
            render(&view);
            let motion = popup_motion::PopupMotion::attach(&view);
            view.invoke_eq_motion_requested();
            drop(motion);
            for request in 0..3 {
                view.global::<super::PopupPolicy>().set_speed(17);
                match request {
                    0 => view.invoke_eq_motion_requested(),
                    1 => view.global::<super::PopupPolicy>().invoke_requested(),
                    _ => view.global::<super::PopupPolicy>().invoke_activity_changed(),
                }
                assert_eq!(
                    view.global::<super::PopupPolicy>().get_speed(),
                    17,
                    "retired callback {request}"
                );
                assert!(!view.get_eq_motion_active());
            }
            view.hide().unwrap();
        })
        .unwrap()
        .join()
        .unwrap();
}
