//! Explicit native resource workload. Uses existing U hooks; no playback.
use super::*;
use crate::ui::eq_coordinator::Coordinator;
use kouphonic::application::{Application, ApplicationState};
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use windows::Win32::{
    Media::Audio::{Endpoints::IAudioEndpointVolume, *},
    System::Com::*,
};

fn volume_snapshot() -> Result<(String, f32), String> {
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED)
            .ok()
            .map_err(|e| e.to_string())?;
        let _apartment = Apartment;
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(|e| e.to_string())?;
        let device = enumerator
            .GetDefaultAudioEndpoint(eRender, eMultimedia)
            .map_err(|e| e.to_string())?;
        let raw = device.GetId().map_err(|e| e.to_string())?;
        let id = raw.to_string();
        CoTaskMemFree(Some(raw.0.cast()));
        let id = id.map_err(|e| e.to_string())?;
        let volume: IAudioEndpointVolume = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| e.to_string())?;
        let scalar = volume
            .GetMasterVolumeLevelScalar()
            .map_err(|e| e.to_string())?;
        if (scalar * 100.).round() != 2. {
            return Err(format!(
                "Endpoint volume must be displayed2, observed {scalar}"
            ));
        }
        Ok((id, scalar))
    }
}
fn event(origin: Instant, phase: &str, cycle: usize, values: Value) {
    println!(
        "NATIVE_U_RESOURCE {}",
        json!({
            "ns":origin.elapsed().as_nanos() as u64,"phase":phase,"cycle":cycle,"values":values
        })
    );
}
fn graph_owners(binding: &Binding) -> Value {
    let graph = binding.graph.borrow();
    let probe = graph.resource_probe();
    let worker = probe.snapshot();
    let result = graph.result.as_ref().map(|r| r.resource_snapshot());
    let mut snapshots = vec![&worker.cache];
    if let Some(result) = &result {
        snapshots.push(result);
    }
    let bytes = CurveSnapshot::unique_vertex_capacity_bytes(snapshots);
    let curves: Vec<_> = worker
        .cache
        .curves
        .iter()
        .map(|c| {
            json!({
                "id":c.id,"vertices_id":c.vertices_id,"len":c.len,"capacity":c.capacity,
                "limit":c.vertex_limit,"payload_live":c.weak.upgrade().is_some()
            })
        })
        .collect();
    json!({"active":worker.active,"pending":worker.pending,"reply":worker.reply,
        "started":worker.started,"finished":worker.finished,"cache_curves":curves,
        "unique_vertex_capacity_bytes":bytes,"point_rows":binding.points.row_count(),
        "scalar_rows":binding.scalars.row_count(),"profile_rows":binding.names.row_count(),
        "tick_rows":binding.graph_ticks.row_count(),"counters":format!("{:?}",graph.counters())})
}
fn fixture() -> kouphonic::settings::Settings {
    let mut settings = kouphonic::settings::Settings::default();
    settings.volume_percent = 2;
    settings.eq.profiles = BoundedVec::new(
        (1..=8)
            .map(|id| {
                let mut p = EqProfile::flat(
                    ProfileId::new(id).unwrap(),
                    ProfileName::new(&format!("Native resource 音楽 {id}")).unwrap(),
                );
                p.enabled = true;
                p.points = BoundedVec::new(
                    resource_publication(id, true)
                        .intent
                        .shape
                        .points
                        .as_slice()
                        .iter()
                        .enumerate()
                        .map(|(i, p)| EqPoint {
                            id: PointId::new((id - 1) * 32 + i as u64 + 1).unwrap(),
                            ..p.clone()
                        })
                        .collect(),
                )
                .unwrap();
                p
            })
            .collect(),
    )
    .unwrap();
    settings.eq.next_profile_id = ProfileId::new(9).unwrap();
    settings.eq.next_point_id = PointId::new(257).unwrap();
    settings
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Ready,
    Warmup,
    Editing,
    Visible,
    Hidden,
    Closing,
}
struct Drive {
    phase: Phase,
    began: Instant,
    cycle: usize,
    base_revision: u64,
    hidden_counters: Option<crate::ui::eq_graph::Counters>,
    observations: Vec<Value>,
    error: Option<String>,
}
impl Drive {
    fn begin_edit(
        &mut self,
        view: &MainWindow,
        app: &Application,
        origin: Instant,
    ) -> Result<(), String> {
        let snapshot = app.snapshot().ok_or("Missing ready snapshot")?;
        self.base_revision = snapshot.eq.saved.revision.get();
        view.invoke_eq_open();
        let token = view.invoke_eq_begin("1".into(), 3);
        if token.is_empty() {
            return Err("Point edit was not admitted".into());
        }
        view.invoke_eq_edit(token.clone(), ["1.0", "1.5", "2.0"][self.cycle - 1].into());
        view.invoke_eq_finish(token, false);
        self.phase = Phase::Editing;
        self.began = Instant::now();
        event(
            origin,
            "edit_submitted",
            self.cycle,
            json!({"base_revision":self.base_revision}),
        );
        Ok(())
    }
    fn advance(
        &mut self,
        view: &MainWindow,
        app: &Application,
        coordinator: &Coordinator,
        binding: &Binding,
        origin: Instant,
    ) -> Result<bool, String> {
        let Some(snapshot) = app.snapshot() else {
            if self.began.elapsed() > Duration::from_secs(15) {
                return Err("Application snapshot/readiness deadline".into());
            }
            return Ok(false);
        };
        coordinator.present(&snapshot);
        if snapshot.error.is_some() || snapshot.shutdown_error.is_some() {
            return Err(format!(
                "Application error {:?} / {:?}",
                snapshot.error, snapshot.shutdown_error
            ));
        }
        match self.phase {
            Phase::Ready if snapshot.state == ApplicationState::Ready => {
                if snapshot.eq.saved.profiles.as_slice().len() != 8
                    || (snapshot.gain * 100.).round() != 2.
                {
                    return Err("Ready fixture mismatch".into());
                }
                self.phase = Phase::Warmup;
                self.began = Instant::now();
                event(origin, "warmup_hidden_start", 0, graph_owners(binding));
            }
            Phase::Ready if self.began.elapsed() > Duration::from_secs(15) => {
                return Err("Ready deadline".into());
            }
            Phase::Warmup if self.began.elapsed() >= Duration::from_secs(10) => {
                self.cycle = 1;
                self.begin_edit(view, app, origin)?;
            }
            Phase::Editing => {
                let graph = binding.graph.borrow();
                let matches = graph.result.as_ref().is_some_and(|result| {
                    snapshot.eq.saved.revision.get() > self.base_revision
                        && snapshot
                            .eq
                            .saved
                            .active_profile()
                            .is_ok_and(|p| result.intent.shape.points == p.points)
                });
                drop(graph);
                if matches && !binding.editor.borrow().pending() {
                    let value = graph_owners(binding);
                    self.observations
                        .push(json!({"cycle":self.cycle,"visible":value}));
                    self.phase = Phase::Visible;
                    self.began = Instant::now();
                    event(
                        origin,
                        "visible_idle_start",
                        self.cycle,
                        graph_owners(binding),
                    );
                } else if self.began.elapsed() > Duration::from_secs(15) {
                    return Err("Saved/graph readiness deadline".into());
                }
            }
            Phase::Visible if self.began.elapsed() >= Duration::from_secs(8) => {
                event(
                    origin,
                    "visible_idle_end",
                    self.cycle,
                    graph_owners(binding),
                );
                view.invoke_eq_close();
                self.hidden_counters = Some(binding.graph.borrow().counters());
                self.phase = Phase::Hidden;
                self.began = Instant::now();
                event(
                    origin,
                    "hidden_idle_start",
                    self.cycle,
                    graph_owners(binding),
                );
            }
            Phase::Hidden if self.began.elapsed() >= Duration::from_secs(8) => {
                let worker = binding.graph.borrow().resource_probe().snapshot();
                if worker.active
                    || worker.pending
                    || worker.reply
                    || Some(binding.graph.borrow().counters()) != self.hidden_counters
                {
                    return Err("Hidden worker did not remain quiescent".into());
                }
                event(origin, "hidden_idle_end", self.cycle, graph_owners(binding));
                if self.cycle < 3 {
                    self.cycle += 1;
                    self.begin_edit(view, app, origin)?;
                } else {
                    app.request_close();
                    self.phase = Phase::Closing;
                }
            }
            Phase::Closing if app.is_finished() => return Ok(true),
            _ => (),
        }
        Ok(false)
    }
}

#[test]
#[ignore = "one explicitly admitted native Winit resource observation"]
fn native_winit_eq_resource_three_cycles() {
    assert_eq!(
        std::env::var("KOUPHONIC_U_NATIVE_OPT_IN").as_deref(),
        Ok("three-cycles-v1")
    );
    let before = volume_snapshot().expect("Volume preflight");
    let paths = kouphonic::storage::AppPaths::from_current_exe().unwrap();
    assert!(
        !paths.settings_path().exists(),
        "Fresh executable installation required"
    );
    std::fs::create_dir_all(paths.root().join("data")).unwrap();
    kouphonic::settings::save_settings(&paths, &fixture()).unwrap();
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into())
        .select()
        .unwrap();
    let view = MainWindow::new().unwrap();
    crate::ui::configure_window_palette(&view);
    view.window().set_size(slint::PhysicalSize::new(1100, 900));
    let app = Rc::new(Application::start().unwrap());
    let coordinator = Rc::new(Coordinator::attach(&view, app.clone()));
    let binding = coordinator.graph_binding();
    let weak_binding = Rc::downgrade(&binding);
    let weak_view = view.as_weak();
    let probe = binding.graph.borrow().resource_probe();
    let origin = Instant::now();
    let state = Rc::new(RefCell::new(Drive {
        phase: Phase::Ready,
        began: Instant::now(),
        cycle: 0,
        base_revision: 0,
        hidden_counters: None,
        observations: Vec::with_capacity(3),
        error: None,
    }));
    let timer = slint::Timer::default();
    {
        let app = app.clone();
        let coordinator = coordinator.clone();
        let binding = binding.clone();
        let weak = view.as_weak();
        let state = state.clone();
        timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(100),
            move || {
                let Some(view) = weak.upgrade() else {
                    app.request_close();
                    let _ = slint::quit_event_loop();
                    return;
                };
                let mut drive = state.borrow_mut();
                if drive.error.is_none() {
                    match drive.advance(&view, &app, &coordinator, &binding, origin) {
                        Ok(true) => {
                            let _ = slint::quit_event_loop();
                        }
                        Ok(false) => (),
                        Err(error) => {
                            event(origin, "failure", drive.cycle, json!({"error":error}));
                            drive.error = Some(error);
                            app.request_close();
                            drive.phase = Phase::Closing;
                        }
                    }
                } else if app.is_finished() {
                    let _ = slint::quit_event_loop();
                }
            },
        );
    }
    view.show().unwrap();
    let loop_result = slint::run_event_loop_until_quit();
    timer.stop();
    drop(timer);
    app.request_close();
    drop(coordinator);
    drop(binding);
    let ui_retirement = kouphonic::ui_lifetime::retire(view, slint::Timer::default());
    let binding_released = weak_binding.upgrade().is_none();
    let component_released = weak_view.upgrade().is_none();
    let application = Rc::try_unwrap(app)
        .map_err(|_| "Application UI owners retained")
        .unwrap();
    let application_join = application.join().map_err(|e| format!("{e:?}"));
    let after = volume_snapshot();
    let settings = kouphonic::settings::load_settings(&paths).unwrap();
    let result = json!({"backend":"winit","renderer":"software","accessibility_feature":true,
        "cycles":state.borrow().cycle,"observations":state.borrow().observations,
        "error":state.borrow().error,"event_loop":loop_result.map_err(|e|e.to_string()),
        "ui_retirement":ui_retirement.map_err(|e|e.to_string()),
        "binding_released":binding_released,"component_released":component_released,
        "graph_original_join":probe.join_outcome(),"graph_shared_released":probe.shared_released(),
        "application_original_join":application_join,"endpoint_before":before,
        "endpoint_after":after,"saved_volume_percent":settings.volume_percent,
        "scope":"native focused EQ host; no playback, startup or full normal-ui acceptance"});
    std::fs::write(
        paths.root().join("data/u-native-resource.json"),
        serde_json::to_vec_pretty(&result).unwrap(),
    )
    .unwrap();
    event(origin, "final", 3, result.clone());
    assert!(result["error"].is_null());
    assert_eq!(result["cycles"], 3);
    assert_eq!(result["binding_released"], true);
    assert_eq!(result["component_released"], true);
    assert_eq!(result["graph_original_join"], json!([1, true]));
    assert_eq!(result["graph_shared_released"], true);
    assert_eq!(result["event_loop"], json!({"Ok":null}));
    assert_eq!(result["ui_retirement"], json!({"Ok":null}));
    assert_eq!(result["application_original_join"], json!({"Ok":null}));
    assert_eq!(result["endpoint_before"], result["endpoint_after"]["Ok"]);
    assert_eq!(settings.volume_percent, 2);
}
