// GPL-3.0-only. Focused software geometry/render checks; no native or audio owner.
use slint::ComponentHandle;
use std::{cell::Cell, io::Write, rc::Rc, time::Duration};
slint::slint! {
    export { Palette } from "std-widgets.slint";
    import { DestinationPicker, DestinationPickerRow } from "../../src/destination_picker.slint";
    import { ButtonIcon } from "../../src/button_icon.slint";
    import { RepeatButton } from "../../src/repeat_button.slint";
    import { EqIconButton } from "../../src/eq_icon_button.slint";
    import { CardRect, UiColors } from "../../src/workspace.slint";
    export component WidgetPickerHarness inherits Window {
        preferred-width:1000px;preferred-height:700px;min-width:0px;min-height:0px;max-width:10000px;max-height:10000px;
        default-font-family:"Segoe UI";default-font-size:root.regular*1px;
        background:UiColors.window;
        in-out property <float> regular:14;in-out property <float> title-size:20;
        in-out property <bool> shown;in-out property <bool> pending;in-out property <bool> loading;
        in-out property <bool> ready:true;in-out property <string> revision:"page-1";
        in-out property <string> error;in-out property <float> notification-bottom;
        in-out property <int> speed:3;in-out property <bool> motion:true;
        in property <[DestinationPickerRow]> rows;
        out property <int> background-wheels;
        out property <CardRect> surface:picker.surface-rect;
        out property <CardRect> heading:picker.playlist-heading;
        out property <CardRect> status:picker.playlist-status;
        out property <CardRect> left:picker.playlist-column-rect;
        out property <CardRect> right:picker.queue-column-rect;
        out property <CardRect> creation:picker.playlist-creation-absolute;
        out property <float> overflow:picker.playlist-body-overflow/1px;
        out property <float> extent:picker.playlist-status-content-height/1px;
        out property <string> message:picker.playlist-status-text;
        out property <string> queue-message:picker.queue-status-text;
        out property <float> progress:picker.opening-progress;
        out property <bool> animating:picker.motion-active;
        public function focus-create(){picker.focus-playlist-input();}
        TouchArea { scroll-event(event) => { root.background-wheels += 1; return accept; } }
        picker:=DestinationPicker {
            width:parent.width;height:parent.height;notification-bottom:root.notification-bottom*1px;
            title-font-size:root.title-size*1px;motion-speed:root.speed;motion-allowed:root.motion;
            shown<=>root.shown;session:"source-1";source-ready:root.ready;
            pending:root.pending;playlists:root.rows;playlist-revision:root.revision;queue-revision:root.revision;
            playlist-loading:root.loading;queue-loading:root.loading;playlist-error:root.error;
        }
    }
    export component WidgetIconHarness inherits Window {
        width:300px;height:100px;background:#212021;
        in-out property <float> edge:40;in-out property <bool> enabled:true;
        out property <float> icon-edge:face.box-edge/1px;
        face:=ButtonIcon {x:10px;y:10px;face-width:root.edge*1px;face-height:root.edge*1px;source:@image-url("../../assets/icons/next-track.svg");enabled:root.enabled;}
        ButtonIcon {x:80px;y:10px;face-width:root.edge*1px;face-height:root.edge*1px;source:@image-url("../../assets/icons/equalizer.svg");enabled:root.enabled;}
        RepeatButton {x:150px;y:10px;width:root.edge*1px;height:root.edge*1px;enabled:root.enabled;}
        EqIconButton {x:220px;y:10px;width:root.edge*1px;height:root.edge*1px;glyph:"\u{e710}";label:"Add";enabled:root.enabled;}
    }
}
#[test]
fn fading_picker_keeps_its_painted_position_and_releases_wheel_input() {
    use slint::platform::WindowEvent;
    let time = platform();
    let view = WidgetPickerHarness::new().unwrap();
    view.window().set_size(slint::PhysicalSize::new(624, 441));
    view.set_speed(0);
    view.set_rows(slint::ModelRc::new(slint::VecModel::from(
        (0..48).map(|index| DestinationPickerRow {
            token: index.to_string().into(),
            label: format!("Playlist {index}").into(),
            ready: true,
            enabled: true,
            ..Default::default()
        }).collect::<Vec<_>>(),
    )));
    view.show().unwrap();
    view.set_shown(true);
    render(&view);
    time.set(Duration::from_millis(300));
    render(&view);
    let scroll = |dx, dy| {
        view.window().dispatch_event(WindowEvent::PointerScrolled {
            position: slint::LogicalPosition::new(150., 140.),
            delta_x: dx, delta_y: dy,
        });
        render(&view);
    };
    let initial = view.get_status();
    scroll(0., -160.);
    scroll(-40., 0.);
    let scrolled = view.get_status();
    let scrolled_heading = view.get_heading();
    let scrolled_creation = view.get_creation();
    assert!(scrolled.y < initial.y);
    assert!(scrolled.x < initial.x);
    assert_eq!(view.get_background_wheels(), 0);
    view.set_shown(false);
    render(&view);
    assert!(view.get_progress() > 0.);
    assert_eq!(view.get_status(), scrolled,
        "heading {scrolled_heading:?} -> {:?}, creation {scrolled_creation:?} -> {:?}",
        view.get_heading(), view.get_creation());
    scroll(40., 0.);
    scroll(0., 160.);
    assert_eq!(view.get_background_wheels(), 2);
    assert_eq!(view.get_status(), scrolled);
}
fn platform() -> Rc<Cell<Duration>> {
    struct Software(Rc<Cell<Duration>>);
    impl slint::platform::Platform for Software {
        fn create_window_adapter(&self)->Result<Rc<dyn slint::platform::WindowAdapter>,slint::PlatformError>{
            Ok(slint::platform::software_renderer::MinimalSoftwareWindow::new(slint::platform::software_renderer::RepaintBufferType::ReusedBuffer))
        }
        fn duration_since_start(&self)->Duration{self.0.get()}
    }
    let time=Rc::new(Cell::new(Duration::from_millis(1)));
    slint::platform::set_platform(Box::new(Software(time.clone()))).unwrap();time
}
fn render(view:&impl ComponentHandle){slint::platform::update_timers_and_animations();view.window().take_snapshot().unwrap();}
fn snapshot(view:&impl ComponentHandle,name:&str){
    let Some(folder)=std::env::var_os("KOUPHONIC_WIDGET_QA_DIR") else{return};
    let folder=std::path::PathBuf::from(folder);
    assert!(folder.is_absolute()&&folder.starts_with(std::env::current_dir().unwrap().join("dev/artifacts")));
    let image=view.window().take_snapshot().unwrap();
    let mut file=std::io::BufWriter::new(std::fs::File::create_new(folder.join(format!("{name}.ppm"))).unwrap());
    write!(file,"P6\n{} {}\n255\n",image.width(),image.height()).unwrap();
    for p in image.as_slice(){file.write_all(&[p.r,p.g,p.b]).unwrap();}
}
#[test]
fn widgets_empty_pending_error_extent_and_independent_fonts_fit_window_bounds(){
    let _time=platform();let view=WidgetPickerHarness::new().unwrap();view.global::<Palette>().set_color_scheme(slint::language::ColorScheme::Dark);view.show().unwrap();view.set_shown(true);
    for (width,height,notification_bottom,large,regular) in [(1000,700,0.,20.,14.),(624,441,80.,40.,10.),(624,441,100.,10.,40.),(1200,441,100.,40.,40.),(624,900,200.,40.,40.)]{
        view.window().set_size(slint::PhysicalSize::new(width,height));view.set_notification_bottom(notification_bottom);view.set_title_size(large);view.set_regular(regular);render(&view);
        let surface=view.get_surface();let heading=view.get_heading();let status=view.get_status();
        assert!((surface.y - notification_bottom - 8.).abs() < 0.1);
        assert!((surface.y + surface.height - height as f32 + 8.).abs() < 0.1);
        assert!(heading.height>=large,"heading must measure the independent title font: {heading:?}");
        assert!(status.y>=heading.y+heading.height+7.9,"message overlaps heading: {heading:?} {status:?}");
        assert!(status.height>0.&&view.get_extent()>=status.height,"empty text must have declared content extent");
        assert_eq!(view.get_message(),"No destinations");assert_eq!(view.get_queue_message(),"No destinations");
        let left=view.get_left();let right=view.get_right();assert!((right.x-left.x-left.width-16.).abs()<0.5);
        view.invoke_focus_create();render(&view);let create=view.get_creation();
        assert!(create.y>=surface.y&&create.y+create.height<=surface.y+surface.height+0.5,"creation must reveal through internal overflow: {create:?} {surface:?}");
        snapshot(&view,&format!("empty-{width}-{height}-l{large}-r{regular}"));
    }
    view.set_loading(true);render(&view);assert_eq!(view.get_message(),"");assert_eq!(view.get_queue_message(),"");assert_eq!(view.get_extent(),0.);
    view.set_loading(false);view.set_pending(true);render(&view);assert_eq!(view.get_message(),"");
    view.set_pending(false);view.set_revision("".into());render(&view);assert_eq!(view.get_message(),"");
    view.set_revision("page-2".into());view.set_ready(false);render(&view);assert_eq!(view.get_message(),"");
    view.set_ready(true);view.set_error("A bounded destination error that wraps across the narrow column and must remain available through scrolling.".into());render(&view);
    assert!(view.get_status().height>0.&&view.get_extent()>=view.get_status().height);snapshot(&view,"wrapped-error");
    view.set_rows(slint::ModelRc::new(slint::VecModel::from(vec![DestinationPickerRow{token:"p1".into(),label:"Playlist 世界".into(),ready:true,enabled:true,..Default::default()}])));
    view.set_error("".into());render(&view);assert_eq!(view.get_message(),"");assert!(view.get_extent()>0.);
    view.set_error("".into());view.set_regular(10.);view.set_title_size(40.);render(&view);assert!(view.get_heading().height>=40.);
    view.set_title_size(10.);render(&view);assert!(view.get_heading().height<40.,"reverse title update must remeasure");
}
#[test]
fn widgets_opening_is_finite_clamped_and_immediate_when_policy_disallows_motion(){
    let time=platform();let view=WidgetPickerHarness::new().unwrap();view.window().set_size(slint::PhysicalSize::new(624,441));view.set_notification_bottom(60.);view.set_speed(0);view.show().unwrap();render(&view);view.set_shown(true);render(&view);
    assert!(view.get_progress()<1.&&view.get_animating());
    for elapsed in [1,50,130,259,400]{time.set(Duration::from_millis(elapsed));render(&view);let surface=view.get_surface();assert!((surface.y+surface.height-433.).abs()<0.1);}
    assert_eq!(view.get_progress(),1.);assert!(!view.get_animating());
    for (speed,duration) in [(1,182),(2,117)]{
        view.set_shown(false);render(&view);view.set_speed(speed);view.set_shown(true);render(&view);assert!(view.get_progress()<1.);
        let start=time.get();time.set(start+Duration::from_millis(40));view.set_notification_bottom(100.);render(&view);let surface=view.get_surface();assert!((surface.y-108.).abs()<0.1);assert!((surface.y+surface.height-433.).abs()<0.1);
        time.set(start+Duration::from_millis(duration+10));render(&view);assert_eq!(view.get_progress(),1.);assert!(!view.get_animating());view.set_notification_bottom(60.);
    }
    view.set_shown(false);render(&view);
    time.set(time.get()+Duration::from_millis(127));render(&view);assert_eq!(view.get_progress(),0.);
    view.set_motion(false);view.set_shown(true);render(&view);assert_eq!(view.get_progress(),1.);assert!(!view.get_animating());
    view.set_shown(false);render(&view);view.set_motion(true);view.set_speed(3);view.set_shown(true);render(&view);assert_eq!(view.get_progress(),1.);
}
#[test]
fn widgets_icon_boxes_scale_uniformly_and_preserve_intrinsic_artwork(){
    let _time=platform();let view=WidgetIconHarness::new().unwrap();view.global::<Palette>().set_color_scheme(slint::language::ColorScheme::Dark);view.window().set_size(slint::PhysicalSize::new(300,100));view.show().unwrap();
    for edge in [32.,40.,48.]{
        view.set_edge(edge);render(&view);assert!((view.get_icon_edge()-edge*0.6).abs()<0.01);
        let pixels=view.window().take_snapshot().unwrap();let mut lit=0;
        for y in 10..(10.+edge) as usize {for x in 10..(10.+edge) as usize {
            let p=pixels.as_slice()[y*300+x];if p.r>150&&p.g>150&&p.b>150 {lit+=1;let lo=10.+edge*0.2-1.;let hi=10.+edge*0.8+1.;assert!((x as f32)>=lo&&(x as f32)<=hi&&(y as f32)>=lo&&(y as f32)<=hi,"paint must remain inside centered square, preserving intrinsic Next offsets");}
        }}assert!(lit>5);snapshot(&view,&format!("icons-{edge}"));
    }
    view.set_enabled(false);render(&view);snapshot(&view,"icons-disabled");
}
