//! Real software-rendered recovery presentation; no recovery owner is synthesized.
use super::*;

#[test]
fn recovery_notice_dismissal_modal_guards_and_keyboard_keep_pending_evidence() {
    use slint::private_unstable_api::re_exports::{AccessibilityAction as Action, AccessibleStringProperty as Property, WindowInner};
    notice_window(|view| {
        let calls = Rc::new(RefCell::new(Vec::new()));
        let sink = calls.clone(); view.on_exit(move || sink.borrow_mut().push("exit"));
        let sink = calls.clone(); view.on_collection_navigation(move |_| sink.borrow_mut().push("navigation"));
        let sink = calls.clone(); view.on_play_pause(move || sink.borrow_mut().push("play"));
        let sink = calls.clone(); view.on_collection_recovery_retry(move || sink.borrow_mut().push("retry"));
        preferences::register_preferences(view);
        let saved=preferences::read_presentation(view);
        view.set_can_play(true);
        render(view);
        let cached = ["Exit", "Show settings", "Show songs", "Show playlists"].map(|label| accessible(view,label));
        let message = "The original action requires readback; its recovery record is preserved.";
        view.set_collection_recovery_notice(message.into());
        view.set_collection_recovery_available(false);
        render(view);
        assert!(view.get_collection_recovery_visible());
        assert!(view.get_table_modal_blocked());
        view.invoke_application_license_requested();view.invoke_oss_requested(0);
        assert!(!view.get_license_open(),"covered legal callbacks cannot open another modal");
        for item in &cached {
            assert_eq!(item.accessible_string_property(Property::Enabled).as_deref(),Some("false"));
            item.accessible_action(&Action::Default);
        }
        view.invoke_navigate(0);
        view.invoke_choose_settings_category(0);
        assert_eq!(view.get_section(),2);
        assert_eq!(view.get_settings_category(),5);
        assert!(calls.borrow().is_empty());
        view.invoke_threshold_edited(1,"1100".into());
        view.invoke_ratio_edited(0,0.42);
        assert_eq!(preferences::read_presentation(view),saved,"modal refuses direct presentation edits");
        let scroll_before=view.get_settings_scroll_y();
        view.window().dispatch_event(slint::platform::WindowEvent::PointerScrolled {position:slint::LogicalPosition::new(4.,300.),delta_x:0.,delta_y:-300.});
        render(view);
        assert_eq!(view.get_settings_scroll_y(),scroll_before,"modal backdrop consumes wheel input");
        let dismiss = accessible(view,"Dismiss");
        let focus = WindowInner::from_pub(view.window()).focus_item.borrow().upgrade().unwrap();
        key(view,slint::platform::Key::Tab); render(view);
        assert_eq!(WindowInner::from_pub(view.window()).focus_item.borrow().upgrade().unwrap(),focus,"disabled Retry cannot leak keyboard focus");
        let (x,y,w,h) = rect(&dismiss);
        click(view,x+w/2.,y-h*2.);
        assert!(view.get_collection_recovery_visible(),"inside click does not dismiss");
        // The same outside gesture cannot activate a background control.
        let (x,y,w,h) = rect(&cached[2]);
        click(view,x+w/2.,y+h/2.);
        assert!(!view.get_collection_recovery_visible());
        assert_eq!(view.get_collection_recovery_notice(),message);
        assert!(calls.borrow().is_empty());
        view.set_collection_recovery_notice(message.into()); render(view);
        assert!(!view.get_collection_recovery_visible(),"unchanged polls cannot reopen a dismissed notice");
        view.set_collection_recovery_notice("".into()); render(view);
        view.set_collection_recovery_notice(message.into());
        view.set_collection_recovery_available(true); render(view);
        assert!(view.get_collection_recovery_visible(),"new recovery episode can reopen");
        key(view,slint::platform::Key::Tab);
        key(view,slint::platform::Key::Return); render(view);
        assert_eq!(&*calls.borrow(),&["retry"]);
        key(view,slint::platform::Key::Escape); render(view);
        assert!(!view.get_collection_recovery_visible());
        assert_eq!(view.get_collection_recovery_notice(),message);
        for font in [14.,40.] {
            view.set_song_font_size(font);
            view.window().set_size(slint::LogicalSize::new(624.,441.));
            view.set_collection_recovery_notice(format!("Recovery at font {font}: 音楽").into());
            render(view);
            assert_eq!(active_focus_flags(view),1,"reopening retains exactly one focus indicator");
            snapshot(view,&format!("recovery-notice-{font}.png"));
            let (x,y,w,h)=rect(&accessible(view,"Dismiss"));
            assert!(x>=0. && x+w<=624. && y>=0. && y+h<=441.);
            accessible(view,"Dismiss").accessible_action(&Action::Default); render(view);
            assert!(!view.get_collection_recovery_visible());
        }
    });
}

#[test]
fn recovery_notice_nested_dialogs_keep_actions_fenced_and_restore_exact_focus() {
    use slint::private_unstable_api::re_exports::{AccessibilityAction as Action, AccessibleStringProperty as Property, WindowInner};
    notice_window(|view| {
        let calls=Rc::new(RefCell::new(Vec::new()));
        let sink=calls.clone();view.on_source_cancel(move |_| sink.borrow_mut().push("cancel source"));
        let sink=calls.clone();view.on_source_confirm(move |_| sink.borrow_mut().push("remove source"));
        let sink=calls.clone();view.on_metadata_page(move |_| sink.borrow_mut().push("page details"));
        for kind in [0,1,2] {
            if kind==0 {
                view.invoke_choose_settings_category(0);
                view.set_source_confirm_token("nested-confirmation".into());
                view.set_source_confirm_path("Generated 音楽".into());
                view.set_source_confirm_open(true);
            } else if kind==1 {
                view.invoke_show_information_popup();
                view.set_metadata_details_capture_available(true);
                view.set_metadata_details_pending(false);
                view.set_metadata_details_next(true);
            } else {
                view.invoke_choose_settings_category(5);
                view.invoke_application_license_requested();
            }
            render(view);
            key(view,slint::platform::Key::Tab);render(view);
            let original=WindowInner::from_pub(view.window()).focus_item.borrow().upgrade().unwrap();
            let labels=if kind==0 {vec!["Cancel","Remove source"]} else if kind==1 {vec!["Close details","First page / Retry","More values"]}else{vec!["Close"]};
            let controls=labels.iter().map(|label|accessible(view,label)).collect::<Vec<_>>();
            view.set_collection_recovery_notice(format!("Recovery cover {kind}").into());render(view);
            let covering=WindowInner::from_pub(view.window()).focus_item.borrow().upgrade().unwrap();
            for control in &controls {
                assert_eq!(control.accessible_string_property(Property::Enabled).as_deref(),Some("false"));
                control.accessible_action(&Action::Default);
            }
            view.invoke_dismiss_information_popup();view.invoke_dismiss_license();render(view);
            assert!(calls.borrow().is_empty(),"covered dialog emitted actions: {:?}",calls.borrow());
            assert_eq!(WindowInner::from_pub(view.window()).focus_item.borrow().upgrade().unwrap(),covering,"cached disabled action must not steal focus");
            assert!(if kind==0 {view.get_source_confirm_open()}else if kind==1 {view.get_information_popup()}else{view.get_license_open()});
            // Outside click dismisses only recovery, then restores the exact
            // still-live underlying dialog control, including its page action.
            click(view,2.,2.);
            assert!(!view.get_collection_recovery_visible());
            assert_eq!(WindowInner::from_pub(view.window()).focus_item.borrow().upgrade().unwrap(),original,"restore original nested focus target for kind {kind}");
            assert_eq!(active_focus_flags(view),1);
            assert_eq!(view.get_collection_recovery_notice(),format!("Recovery cover {kind}"));
            if kind==0 {view.set_source_confirm_open(false);}else if kind==1 {view.invoke_dismiss_information_popup();}else{view.invoke_dismiss_license();}
            view.set_collection_recovery_notice("".into());render(view);
        }
    });
}
#[test]
fn recovery_notice_preserves_field_delete_and_reset_confirmations() {
    use slint::private_unstable_api::re_exports::{AccessibilityAction as Action, AccessibleStringProperty as Property, WindowInner};
    notice_window(|view| {
        view.invoke_choose_settings_category(0);
        view.set_field_revision("fields-retained".into());
        view.set_field_settings_rows(slint::ModelRc::new(slint::VecModel::from(vec![
            FieldSettingsRow {token:"2".into(),name:"Artist".into(),icon_index:0,songs:true,sidebar:true,locked:false},
        ])));
        let calls=Rc::new(RefCell::new(Vec::new()));
        let sink=calls.clone();view.on_field_delete(move |token,revision|sink.borrow_mut().push(format!("delete:{token}:{revision}")));
        let sink=calls.clone();view.on_field_reset(move |revision|sink.borrow_mut().push(format!("reset:{revision}")));
        render(view);
        for deleting in [false,true] {
            if deleting {accessible(view,"Delete Artist").accessible_action(&Action::Default);}else{view.invoke_open_field_reset();}
            render(view);
            let label=if deleting {"Delete field"}else{"Reset all fields"};
            let confirm=accessible_matching(view,label,true);let cancel=accessible(view,"Cancel");
            key(view,slint::platform::Key::Tab);render(view);
            let original=WindowInner::from_pub(view.window()).focus_item.borrow().upgrade().unwrap();
            view.set_collection_recovery_notice(format!("Covered field confirmation {deleting}").into());render(view);
            let covering=WindowInner::from_pub(view.window()).focus_item.borrow().upgrade().unwrap();
            for item in [&confirm,&cancel] {
                assert!(item.is_visible(),"recovery must preserve the original confirmation");
                assert_eq!(item.accessible_string_property(Property::Enabled).as_deref(),Some("false"));
                item.accessible_action(&Action::Default);
            }
            render(view);assert!(calls.borrow().is_empty());
            assert_eq!(WindowInner::from_pub(view.window()).focus_item.borrow().upgrade().unwrap(),covering);
            click(view,2.,2.);
            assert!(view.get_table_modal_blocked(),"the original field confirmation remains open");
            assert_eq!(WindowInner::from_pub(view.window()).focus_item.borrow().upgrade().unwrap(),original);
            assert_eq!(active_focus_flags(view),1);
            accessible_matching(view,label,true).accessible_action(&Action::Default);render(view);
            assert_eq!(&*calls.borrow(),&[if deleting {"delete:2:fields-retained"}else{"reset:fields-retained"}]);
            calls.borrow_mut().clear();
            view.set_collection_recovery_notice("".into());render(view);
        }
    });
}

#[test]
fn recovery_notice_blocks_profile_dialog_controls_and_forwarded_callbacks() {
    use slint::private_unstable_api::re_exports::{AccessibilityAction as Action, AccessibleStringProperty as Property, WindowInner};
    notice_window(|view| {
        view.set_eq_visible(true);view.set_eq_available(true);
        let calls=Rc::new(RefCell::new(Vec::new()));
        let sink=calls.clone();view.on_eq_action(move |kind,_|sink.borrow_mut().push(format!("action:{kind}")));
        let sink=calls.clone();view.on_eq_dialog_create(move ||sink.borrow_mut().push("create".into()));
        let sink=calls.clone();view.on_eq_name_edited(move |_|sink.borrow_mut().push("name".into()));
        let sink=calls.clone();view.on_eq_dialog_copy_edited(move |_|sink.borrow_mut().push("copy".into()));
        for kind in [1,2,3] {
            view.set_eq_dialog_name("Retained profile draft 音".into());view.set_eq_dialog_profile("Generated profile".into());view.set_eq_dialog_copy_current(true);view.set_eq_dialog(kind);render(view);
            let label=if kind==1 {"Save"}else if kind==2 {"Delete profile"}else{"Create"};
            let confirm=accessible_matching(view,label,true);let cancel=accessible_matching(view,if kind==3 {"Close"}else{"Cancel"},true);
            if kind == 2 {
                let (cancel_x, cancel_y, cancel_width, _) = rect(&cancel);
                let (confirm_x, confirm_y, confirm_width, _) = rect(&confirm);
                assert!(view.get_eq_dialog_cancel_focused());
                assert!((cancel_y - confirm_y).abs() < 0.5);
                assert!(cancel_width > 0. && confirm_width > 0.);
                assert!((confirm_x - cancel_x - cancel_width - 8.).abs() < 0.5);
            }
            let name=if kind!=2 {Some(accessible(view,"Profile name"))}else{None};
            let copy=if kind==3 {Some(accessible(view,"Copy current profile"))}else{None};
            let original=WindowInner::from_pub(view.window()).focus_item.borrow().upgrade().unwrap();
            view.set_collection_recovery_notice(format!("Covered profile dialog {kind}").into());render(view);
            let covering=WindowInner::from_pub(view.window()).focus_item.borrow().upgrade().unwrap();
            for item in [&confirm,&cancel].into_iter().chain(copy.iter()) {
                assert_eq!(item.accessible_string_property(Property::Enabled).as_deref(),Some("false"));item.accessible_action(&Action::Default);
            }
            if let Some(name)=name {assert_eq!(name.accessible_string_property(Property::Enabled).as_deref(),Some("false"));name.accessible_action(&Action::SetValue("Changed under cover".into()));assert_eq!(name.accessible_string_property(Property::Value).as_deref(),Some("Retained profile draft 音"));}
            render(view);assert!(calls.borrow().is_empty(),"covered dialog forwarded {:?}",calls.borrow());
            assert_eq!(view.get_eq_dialog(),kind);assert_eq!(view.get_eq_dialog_name(),"Retained profile draft 音");assert!(view.get_eq_dialog_copy_current());
            assert_eq!(WindowInner::from_pub(view.window()).focus_item.borrow().upgrade().unwrap(),covering);
            click(view,2.,2.);
            assert_eq!(view.get_eq_dialog(),kind);assert_eq!(WindowInner::from_pub(view.window()).focus_item.borrow().upgrade().unwrap(),original);
            accessible_matching(view,label,true).accessible_action(&Action::Default);render(view);
            assert_eq!(&*calls.borrow(),&[if kind==3 {"create"}else if kind==1 {"action:10"}else{"action:12"}]);
            calls.borrow_mut().clear();view.set_eq_dialog(0);view.set_collection_recovery_notice("".into());render(view);
        }
    });
}
