//! Finite actual-owner software timing; no native window, Release or frame claim.
use super::*;
use kouphonic::collections::navigation_timing as timing;
use std::sync::Mutex;
struct RealtimePlatform { window:Rc<MinimalSoftwareWindow>, origin:Instant }
impl Platform for RealtimePlatform {
    fn create_window_adapter(&self)->Result<Rc<dyn WindowAdapter>,slint::PlatformError>{Ok(self.window.clone())}
    fn duration_since_start(&self)->Duration{self.origin.elapsed()}
}
struct Driver {
    owner:Rc<Coordinator>,view:MainWindow,model:Rc<ContinuousModel>,window:Rc<MinimalSoftwareWindow>,
    app:Rc<Application>,events:Arc<Mutex<std::collections::VecDeque<kouphonic::application::CollectionContinuationDelivery>>>,
    fallback:Instant,_root:crate::test_support::Sandbox,
}
impl Driver {
    fn new()->Self {
        let root=crate::test_support::Sandbox::new("navigation-stage");
        let seed=std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("dev/target/ui-continuity-20261031-r1/native-baseline/measured-seed");
        std::fs::create_dir_all(root.paths.database_path().parent().unwrap()).unwrap();
        std::fs::copy(seed.join("library.db"),root.paths.database_path()).unwrap();
        std::fs::copy(seed.join("settings.json"),root.paths.settings_path()).unwrap();
        let window=MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
        slint::platform::set_platform(Box::new(RealtimePlatform{window:window.clone(),origin:Instant::now()})).unwrap();
        let view=MainWindow::new().unwrap();
        view.window().set_size(slint::LogicalSize::new(1000.,700.));
        view.set_shown_scene(view.get_target_scene());view.set_motion_speed_index(3);view.show().unwrap();
        let app=Rc::new(Application::start_at(root.paths.clone()).unwrap());
        let events=Arc::new(Mutex::new(std::collections::VecDeque::new()));
        let queue=events.clone();
        CONTINUATION_TEST_POST.with(|slot|*slot.borrow_mut()=Some(Box::new(move |delivery|{queue.lock().unwrap().push_back(delivery);true})));
        let model=Rc::new(ContinuousModel::new());
        view.set_rows(ModelRc::from(Rc::new(ContinuousListModel(model.clone()))));view.set_song_data(ModelRc::from(model.clone()));
        let owner=Coordinator::attach(&view,app.clone(),model.clone());
        let mut driver=Self{owner,view,model,window,app,events,fallback:Instant::now(),_root:root};
        driver.until(|d| d.view.get_track_content_state()==crate::ui::TrackContentState::Populated && d.view.get_table_selection_ready());
        driver
    }
    fn tick(&mut self) {
        {let mut events=self.events.lock().unwrap();assert!(events.len()<=1,"Affine post bound");while let Some(event)=events.pop_front(){if event.delivered(){self.view.invoke_collection_continuation_ready();}}}
        slint::platform::update_timers_and_animations();
        if Instant::now()>=self.fallback {
            self.fallback=Instant::now()+Duration::from_millis(100);
            turn(&self.owner,&self.view,&self.model,&self.window);
        } else {render(&self.window);}
        std::thread::sleep(Duration::from_millis(1));
    }
    fn until(&mut self,p:impl Fn(&Self)->bool) {
        let end=Instant::now()+Duration::from_secs(20);
        while !p(self){assert!(Instant::now()<end,"Software endpoint timeout: {:?}",self.owner.error_message());self.tick();}
    }
    fn settle(&mut self){self.until(|d|d.owner.pending.borrow().is_empty() && d.events.lock().unwrap().is_empty() && !d.owner.continuation_scheduled.get());}
    fn export(&self){if timing::enabled(){timing::checkpoint(&mut std::io::stdout().lock()).unwrap();}}
    fn visit(&mut self,id:u64,destination:u64) {
        self.settle();
        let before=timing::losses();let begin=Instant::now();
        timing::record(timing::Kind::Input,id,[destination,1,0,0]);
        match destination {
            0=>self.view.invoke_group_field("1".into(),self.view.get_group_scope(),self.view.get_group_display()),
            1=>self.view.invoke_group_field("2".into(),self.view.get_group_scope(),self.view.get_group_display()),
            2=>{let row=self.view.get_group_values().row_data(0).unwrap();self.view.invoke_group_opened(row.token,self.view.get_group_scope(),self.view.get_group_display());},
            _=>unreachable!(),
        }
        let mut content=None;let mut action=None;
        let end=Instant::now()+Duration::from_secs(20);
        while content.is_none() || action.is_none() {
            assert!(Instant::now()<end,"Stage endpoint timeout: {:?}",self.owner.error_message());self.tick();
            let populated=if destination==1 {self.view.get_section()==5 && self.view.get_group_values().row_count()==26} else {
                self.view.get_section()==0 && self.view.get_track_content_state()==crate::ui::TrackContentState::Populated
                    && self.owner.fields.display.borrow().count==Some(if destination==0{260}else{10})
            };
            if populated && content.is_none(){content=Some(begin.elapsed().as_micros() as u64);}
            let mut ready=if destination==1 {populated && self.view.get_group_selection_ready()} else {populated && self.view.get_table_selection_ready() && self.owner.table.visible.borrow().iter().all(|r|r.checked.is_some())};
            if ready && destination!=1 && action.is_none() {
                let row=self.owner.table.visible.borrow()[0];
                let press=crate::ui::SongPress {valid:true,scope:self.view.get_table_scope(),display:self.view.get_table_display(),identity:format!("t:{}",row.track.get()).into(),index:row.index as i32,checked:row.checked.unwrap(),action:0,..Default::default()};
                ready=self.view.invoke_table_press_validate(press).valid;
                // Observe fresh input validation only; no check/action mutation.
                self.view.invoke_retire_table_presses();
            }
            if ready && action.is_none(){
                action=Some(begin.elapsed().as_micros() as u64);
                timing::record(timing::Kind::ActionProbe,id,[destination,1,if destination==1{2}else{1},0]);
            }
        }
        let after=timing::losses();
        timing::record(timing::Kind::SpanEnd,id,[destination,content.unwrap(),action.unwrap(),u64::from(before!=after)]);
        // Collector framing/export is outside the admitted interval.
        println!("SOFTWARE_CASE {}",serde_json::json!({"id":id,"destination":destination,"content_us":content,"action_observation_us":action,"action_endpoint":if destination==1{"current group action predicate"}else{"first tested fresh row validation"},"loss_before":before,"loss_after":after,"censored":before!=after,"exact_content_render_us":null,"native_pixel_bracket":null}));
        self.settle();self.export();
    }
    fn finish(mut self){
        self.owner.begin_close(&self.view);self.until(|d|d.owner.close_ready());
        self.app.request_close();self.until(|d|d.app.is_finished());
        self.view.set_rows(ModelRc::default());self.view.set_song_data(ModelRc::default());self.view.hide().unwrap();
        drop(self.view);assert!(self.owner.finish_renderer_retirement());drop(self.owner);drop(self.model);
        Rc::try_unwrap(self.app).ok().unwrap().join().unwrap();
        while let Some(event)=self.events.lock().unwrap().pop_front(){event.discard();}
    }
}
#[test]
fn navigation_stage_finite_current_owner_cohort() {
    let mut driver=Driver::new();
    let result=std::panic::catch_unwind(std::panic::AssertUnwindSafe(||{
        println!("SOFTWARE_CONTEXT profile=opt0-debug-assertions-thinLTO window=1000x700 scale=1 real-clock=true fallback=100ms continuation=16ms rounds=warmup+5 seed=closed-B609 trace={}",timing::enabled());
        driver.view.invoke_navigate(1);driver.until(|d|d.view.get_playlist_selection_ready());driver.settle();driver.export();
        for round in 0..=5 {
            for destination in 0..3 {driver.visit(1+round*3+destination,destination);}
            driver.view.invoke_navigate(1);driver.until(|d|d.view.get_playlist_selection_ready());driver.settle();
            std::thread::sleep(Duration::from_millis(100));
        }
    }));
    driver.finish();if let Err(e)=result{std::panic::resume_unwind(e);}
}
