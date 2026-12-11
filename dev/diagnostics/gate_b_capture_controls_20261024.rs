//! GPL-3.0-only. Actual original Application capture-failure controls; fake output.
//! Real generated FLAC/runtime may decode; no COM/output endpoint is opened.
use super::*;
use crate::settings;
use std::{sync::atomic::AtomicBool, thread, time::Duration};
mod admission {
    pub const REVIEWED_ENDPOINT: &str = super::witness::ENDPOINT;
}
#[path = "support/gate_a_output_20261024.rs"]
mod output;
struct ProbeDevice {
    inner: output::Device,
    log: Arc<t::diagnostic_events::EventLog>,
}
impl t::Device for ProbeDevice {
    fn clock(&mut self) -> t::Result<(u64, u64)> {
        self.inner.clock()
    }
    fn write(&mut self, n: usize, b: &[u8]) -> t::Result<()> {
        self.inner.write(n, b)
    }
    fn halt(&mut self) -> t::Result<()> {
        self.inner.halt()
    }
    fn test_pre_eq(&mut self, m: pcm::BlockMeta, o: usize, n: usize, p: pcm::PreparedView<'_>) {
        self.inner.test_pre_eq(m, o, n, p)
    }
}
impl s::Output for ProbeDevice {
    fn test_worker_probe(&self) -> Option<Arc<t::diagnostic_events::EventLog>> {
        Some(self.log.clone())
    }
    fn test_transport_resources(&mut self, l: t::Limits, n: usize) {
        self.inner.test_transport_resources(l, n)
    }
    fn test_startup_observe(&mut self, v: s::StartupObservation) {
        self.inner.test_startup_observe(v)
    }
    fn start(&mut self) -> t::Result<()> {
        self.inner.start()
    }
    fn available(&mut self) -> t::Result<usize> {
        self.inner.available()
    }
    fn wait(&mut self, ms: u32) -> t::Result<bool> {
        self.inner.wait(ms)
    }
    fn close(self) -> t::Result<()> {
        self.inner.close()
    }
}
struct ProbeFactory {
    inner: output::Factory,
    log: Arc<t::diagnostic_events::EventLog>,
}
impl s::OutputFactory for ProbeFactory {
    type Device = ProbeDevice;
    fn open(
        self,
        spec: pcm::StreamSpec,
        a: settings::audio::AudioSettings,
        c: &s::Cancellation,
    ) -> Result<s::Opened<ProbeDevice>, s::OpenFailure> {
        let o = self.inner.open(spec, a, c)?;
        Ok(s::Opened {
            device: ProbeDevice {
                inner: o.device,
                log: self.log,
            },
            decision: o.decision,
            buffer_frames: o.buffer_frames,
            period_frames: o.period_frames,
        })
    }
}
pub(super) fn run() {
    let args: Vec<_> = std::env::args().collect();
    if args.len() != 6
        || args[1] != "--run-gate-b-capture-control"
        || args[2] != "--gate-b-fixtures"
        || args[4] != "--control"
        || !matches!(
            args[5].as_str(),
            "write-fail" | "start-fail" | "receipt-error" | "state-change"
        )
    {
        eprintln!(
            "Strict capture-control mode/fixtures/control required; no runtime/audio initialized"
        );
        std::process::exit(2)
    }
    let exe = std::env::current_exe().unwrap();
    let root = exe.parent().unwrap().to_path_buf();
    let fixtures = std::fs::canonicalize(&args[3]).unwrap();
    assert_eq!(
        fixtures,
        std::fs::canonicalize(root.join("fixtures")).unwrap()
    );
    unsafe { crate::playback::runtime::initialize() };
    assert!(crate::playback::runtime::get().available());
    let label = args[5].clone();
    let mode = if label == "start-fail" {
        output::Mode::StartFail
    } else if label == "state-change" {
        output::Mode::Hold
    } else {
        output::Mode::WriteFail
    };
    let trace = Arc::new(output::Trace::new(mode));
    let factory_trace = trace.clone();
    let observed = trace.clone();
    let case_root = root.join("cases/src96-default");
    let observed_root = case_root.clone();
    let inject = label == "receipt-error";
    let state_change = label == "state-change";
    let worker = Arc::new(t::diagnostic_events::EventLog::new(1024));
    let factory_worker = worker.clone();
    let observed_worker = worker.clone();
    let controls = Arc::new(Mutex::new(Vec::new()));
    let controlled = controls.clone();
    let control_case = case_root.clone();
    let result = witness::run_for(
        witness::WitnessCampaign::Src96Diagnostic,
        fixtures,
        true,
        move |paths| {
            let trace = factory_trace.clone();
            let worker = factory_worker.clone();
            let factory: PlaybackFactory = Box::new(move |engine, request| {
                let trace = trace.clone();
                let worker = worker.clone();
                DevicePlayback::with_output_factory(
                    engine,
                    request.endpoint,
                    Box::new(move |_, generation| {
                        Ok((
                            crate::platform::output_events::Factory::wrap(ProbeFactory {
                                inner: output::Factory {
                                    trace: trace.clone(),
                                    generation,
                                },
                                log: worker.clone(),
                            }),
                            output::signals(),
                        ))
                    }),
                )
            });
            let app = Application::spawn_inner(Some(paths), Some(factory))?;
            if state_change {
                let client = Application {
                    shared: app.shared.clone(),
                    owner: std::sync::Mutex::new((None, false)),
                };
                let root = control_case.clone();
                controlled.lock().unwrap().push(thread::spawn(move || {
                    while !client.shared.closing.load(Ordering::Acquire)
                        && !root.join("first-applied-playing.json").exists()
                    {
                        thread::sleep(Duration::from_millis(1));
                    }
                    while !client.shared.closing.load(Ordering::Acquire)
                        && client.try_command(Command::Pause).is_err()
                    {
                        thread::sleep(Duration::from_millis(1));
                    }
                    while !client.shared.closing.load(Ordering::Acquire) {
                        thread::sleep(Duration::from_millis(1));
                    }
                    drop(client); // The real original owner has been asked to close.
                }));
            }
            Ok(app)
        },
        move |_, phase| {
            let sessions = observed.sessions.lock().unwrap();
            let rows=sessions.iter().map(|s|{let s=s.lock().unwrap();serde_json::json!({"starts":s.starts,"closes":s.closes,"halts":s.halts,"submitted":s.submitted,"consumed":s.consumed,"phase":format!("{phase:?}"),"actual_fake_output":true})}).collect::<Vec<_>>();
            if inject && phase == witness::ObservationPhase::AfterOriginalJoin {
                witness::capture_first(
                    &observed_root.join("raw-after-original-join.json"),
                    &serde_json::json!({"original_control_sentinel":"must remain unchanged; create_new will fail after original join"}),
                )?;
            }
            Ok(
                serde_json::json!({"fake_output_only":true,"rows":rows,"worker_events":observed_worker.snapshot(),"worker_overflow":observed_worker.overflowed()}),
            )
        },
    );
    let error = result.expect_err("Deliberate first-write/Start failure was hidden");
    for control in controls.lock().unwrap().drain(..) {
        control.join().unwrap();
    }
    let failure: serde_json::Value = serde_json::from_slice(
        &std::fs::read(case_root.join("first-failure-snapshot.json")).unwrap(),
    )
    .unwrap();
    if state_change {
        assert_eq!(failure["phase"], "fixed_service_predicate");
        assert_eq!(failure["state_violation"], true);
        assert_eq!(failure["starvation_violation"], false);
        assert!(case_root.join("first-applied-playing.json").exists());
    } else {
        assert!(
            failure["same_offending_snapshot"]["typed_counters"]["primary_failure"]
                .as_str()
                .unwrap()
                .contains("Some(")
        );
    }
    let events = worker.snapshot();
    assert!(
        events.iter().any(|e| e[1] == 1)
            && events.iter().any(|e| e[1] == 2)
            && events.iter().any(|e| e[1] == 3)
    );
    assert!(
        case_root.join("raw-before-cleanup.json").exists()
            && case_root.join("raw-after-original-join.json").exists()
    );
    let sessions = trace.sessions.lock().unwrap();
    assert_eq!(sessions.len(), 1);
    let stats = sessions[0].lock().unwrap();
    assert_eq!(stats.closes, 1);
    assert!(stats.halts > 0);
    let outcome: serde_json::Value =
        serde_json::from_slice(&std::fs::read(root.join("data/FAILURE.json")).unwrap()).unwrap();
    assert_eq!(outcome["original_join"], true);
    assert!(error.contains("join=Ok(())") && error.contains("durable_saved=true"));
    if inject {
        assert!(error.contains("post-join raw"));
        let kept = std::fs::read_to_string(case_root.join("raw-after-original-join.json")).unwrap();
        assert!(kept.contains("original_control_sentinel"));
    }
    let paths =
        crate::storage::AppPaths::from_executable(&case_root.join("headless-case.exe")).unwrap();
    drop(crate::ownership::InstallationGuard::acquire(&paths).unwrap());
    let report = serde_json::json!({"control":label,"expected_error_preserved":error,"same_offending_snapshot":failure,"original_application_join":true,"original_output_close":stats.closes,"installation_lock_reacquired":true,"fake_output":true,"codec_initialized":true,"native_audio":false});
    std::fs::write(
        root.join("capture-control-result.json"),
        serde_json::to_vec_pretty(&report).unwrap(),
    )
    .unwrap();
    println!(
        "Capture control passed: {label}; original Application/output joined; zero native audio."
    );
}
