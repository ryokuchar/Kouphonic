// GPL-3.0-only. Production components with synthetic values; no desktop/device.
use super::*;
slint::slint! {
    import { CollectionOverview } from "../../src/collection_overview.slint";
    import { CollectionDetailSurface } from "../../src/collection_detail.slint";
    export component ReviewProbe inherits Window {
        preferred-width:300px;preferred-height:700px;min-width:0px;min-height:0px;max-width:10000px;max-height:10000px;
        in-out property <bool> group;
        in-out property <bool> allowed:true;
        in-out property <float> font:14;
        default-font-size:root.font*1px;
        out property <bool> label-contained:overview.create-label-contained;
        out property <length> create-width:overview.create-rect.width;
        out property <length> create-offset:overview.create-scroll-x;
        out property <length> body-y:overview.body-y;
        out property <string> search-draft:detail.search-draft;
        callback created;
        callback opened(string,string,string);
        callback search-settings(string);
        public function focus-create() {overview.focus-create();}
        overview:=CollectionOverview {
            width:parent.width;height:360px;group-mode:root.group;show-create:!root.group;
            heading-label:root.group ? "Artists" : "Playlists";scope:"scope";display:"display";navigation:"visit";
            playlist-rows:[{token:"playlist",name:"Playlist",ready:true}];
            group-rows:[{token:"artist",label:"演奏者",count:"1"}];
            create-requested=>{root.created();}item-opened(t,s,d)=>{root.opened(t,s,d);}
        }
        detail:=CollectionDetailSurface {
            y:370px;width:parent.width;height:200px;show-back:false;show-search:true;
            search-enabled:true;search-context:"search-visit";search-text:"演奏者";
            search-settings-enabled:root.allowed;
            search-settings-requested(context)=>{root.search-settings(context);}
        }
    }
}
fn run_ui(action:impl FnOnce()+Send+'static) {
    std::thread::Builder::new().stack_size(env!("KOUPHONIC_MAIN_STACK_RESERVE_BYTES").parse().unwrap())
        .spawn(move ||{platform();action();}).unwrap().join().unwrap();
}
#[test]
fn playback_ui_review_dock_narrowing_is_monotonic_and_slider_continuous() {
    run_ui(|| {
        let view=MainWindow::new().unwrap();view.set_ready(true);view.show().unwrap();
        for font in [14.,40.] {
            view.set_song_font_size(font);
            let mut eq=true;let mut mute=true;let mut previous=120.;let mut shrinking=0;
            for width in (624..=1200).rev() {
                view.window().set_size(slint::LogicalSize::new(width as f32,900.));
                let next=view.get_dock_volume_slider_width();
                assert!((24. ..=120.).contains(&next));
                assert!(next<=previous+0.01,"slider grew at {width}/{font}");
                assert!(previous-next<=0.6,"slider jumped at {width}/{font}");
                if next<previous {shrinking+=1;}
                previous=next;
                assert!(eq || !view.get_dock_eq_visible(),"EQ returned at {width}/{font}");
                assert!(mute || !view.get_dock_mute_visible(),"Mute returned at {width}/{font}");
                eq=view.get_dock_eq_visible();mute=view.get_dock_mute_visible();
            }
            assert!(shrinking>100);
        }
        view.hide().unwrap();
    });
}
#[test]
fn playback_ui_review_shared_overview_wraps_create_and_preserves_groups() {
    run_ui(|| {
        let view=ReviewProbe::new().unwrap();view.show().unwrap();
        for font in [14.,40.] {
            view.set_font(font);
            for width in [120.,180.,300.,600.] {
                view.window().set_size(slint::LogicalSize::new(width,700.));
                slint::platform::update_timers_and_animations();let _=view.window().take_snapshot().unwrap();
                assert!(view.get_label_contained(),"label {width}/{font}");
                assert!(view.get_create_width()<=width-24.+0.5);
                assert_eq!(view.get_create_offset(),0.);
                view.invoke_focus_create();
            }
        }
        let seen=Rc::new(RefCell::new(Vec::new()));let record=seen.clone();
        view.on_opened(move |t,s,d|record.borrow_mut().push((t,s,d)));
        view.set_group(true);view.set_font(14.);view.window().set_size(slint::LogicalSize::new(300.,700.));
        slint::platform::update_timers_and_animations();let _=view.window().take_snapshot().unwrap();
        let item=accessible(&view,"Open 演奏者");
        use slint::private_unstable_api::re_exports::AccessibilityAction;
        item.accessible_action(&AccessibilityAction::Default);
        assert_eq!(seen.borrow().as_slice(),&[("artist".into(),"scope".into(),"display".into())]);
        view.hide().unwrap();
    });
}
#[test]
fn playback_ui_review_search_document_fence_preserves_draft_and_blocks_settings() {
    run_ui(|| {
        use slint::private_unstable_api::re_exports::{AccessibilityAction, AccessibleStringProperty};
        let view = ReviewProbe::new().unwrap();
        view.window().set_size(slint::LogicalSize::new(600., 700.));
        view.show().unwrap();
        let calls = Rc::new(RefCell::new(Vec::new()));
        let record = calls.clone();
        view.on_search_settings(move |context| record.borrow_mut().push(context));
        slint::platform::update_timers_and_animations();
        let _ = view.window().take_snapshot().unwrap();
        let settings = accessible(&view, "Search settings");
        view.set_allowed(false);
        assert_eq!(view.get_search_draft(), "演奏者");
        assert_eq!(settings.accessible_string_property(AccessibleStringProperty::Enabled).as_deref(), Some("false"));
        settings.accessible_action(&AccessibilityAction::Default);
        assert!(calls.borrow().is_empty());
        view.set_allowed(true);
        settings.accessible_action(&AccessibilityAction::Default);
        assert_eq!(&*calls.borrow(), &["search-visit"]);
        view.hide().unwrap();
    });
}
#[test]
fn playback_ui_review_artist_values_keep_ordinals_sidebar_rules_and_one_lease() {
    let mut info=sample();let mut registry=FieldRegistry::default();
    info.values.extend([Value::project(FieldId::ARTIST,0,"First 演奏者"),Value::project(FieldId::ARTIST,1,"Second")]);
    let lease=info.admission.projection().unwrap();
    let values=information_ui::artist_values(&info,&registry,"scope",&lease);
    assert_eq!(values.row_count(),2);
    for n in 0..2 {let v=values.row_data(n).unwrap();assert_eq!(v.ordinal,n as i32);assert_eq!(v.field,"2");assert_eq!(v.scope,"scope");assert!(v.linked);}
    registry.fields.iter_mut().find(|f|f.id==FieldId::ARTIST).unwrap().sidebar=false;
    assert!(!information_ui::artist_values(&info,&registry,"scope",&lease).row_data(0).unwrap().linked);
    registry.roles.artist=Some(FieldId::COMPOSER);
    let remapped=information_ui::artist_values(&info,&registry,"scope",&lease);
    assert_eq!(remapped.row_count(),2);assert_eq!(remapped.row_data(1).unwrap().field,"11");assert_eq!(remapped.row_data(1).unwrap().ordinal,1);
    // Both model families share the first reservation, leaving the second free.
    assert!(info.admission.projection().is_some());
}
