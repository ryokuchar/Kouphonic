//! GPL-3.0-only. Opt-in detailed witness around the real original WASAPI owner.
//! This observer never constructs a Ready, scope, bank, clock or admission permit.
use crate::{
    application::*,
    pcm,
    platform::output_events::{NativeDevice, NativeFactory},
    playback::{output_policy as policy, session as s, typed_transport as t},
};
use std::{
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};
#[path = "gate_b_capture_controls_20261024.rs"]
mod capture_controls;
#[path = "../tests/common_f32_save_poll_20261024.rs"]
mod save_poll_tests;
#[path = "support/gate_a_headless_20261024.rs"]
mod witness;
pub(crate) fn main_capture_control() {
    capture_controls::run()
}
type DiagnosticStore = Arc<Mutex<Option<Arc<DiagnosticCapture>>>>;
struct DiagnosticCapture {
    began: Instant,
    root: std::path::PathBuf,
    source: pcm::StreamSpec,
    decision: policy::Decision,
    output: Arc<t::diagnostic_events::EventLog>,
    worker: Arc<t::diagnostic_events::EventLog>,
    resources: OnceLock<(t::Limits, usize)>,
    invariant: AtomicBool,
}
impl DiagnosticCapture {
    fn raw(&self) -> serde_json::Value {
        let module_ack = self
            .root
            .parent()
            .and_then(|p| p.parent())
            .ok_or_else(|| "No witness root".to_owned())
            .and_then(|p| {
                std::fs::read(p.join("module-provenance-ack.json")).map_err(|e| e.to_string())
            })
            .and_then(|v| {
                serde_json::from_slice::<serde_json::Value>(&v).map_err(|e| e.to_string())
            });
        serde_json::json!({"diagnostic_raw_only":true,"validation_not_implied":true,"origin":"actual NativeFactory output opened, before transport; both logs use shared Instant","captured_elapsed_ns":self.began.elapsed().as_nanos(),"actual_source":format!("{:?}",self.source),"actual_decision":format!("{:?}",self.decision),"actual_resources":self.resources.get().map(|(l,n)|serde_json::json!({"limits":format!("{l:?}"),"slot_frames":l.slot_frames,"prepared_bytes":l.prepared_bytes,"prepared_frame_capacity":l.prepared_frame_capacity,"native_staging_bytes":n})),"output_events":self.output.snapshot(),"worker_events":self.worker.snapshot(),"worker_fields":["shared_elapsed_ns","kind:1pump/2PipelinePush/3ReadySent","epoch","segment","source_start_or_ready_rate","input_frames_or_ready_total","queued_before_or_ready_queued","pending_before_or_ready_buffer","queued_after_or_ready_period","pending_after","wall_ns","outcome"],"pump_outcomes":"0error,1Produced,2Blocked,3ProducedEnd,4CommittedNext,5Interrupted,6Idle,7Advanced; push1success/0error","output_fields":["shared_elapsed_ns","native_event_kind","data0","data1","data2","data3","data4","data5","data6","data7","unused","unused"],"output_event_kinds":"same original trace:0opened,1barrier,2RenderBegin,3write,4RenderEnd,5Start,6refill,7rawClock(position/frequency),8halt,9close,10cursorCounters(content/starvation/silence/padding/submitted/consumed),11resources/Ready,12revision,13cursor(source/output/physical/ended/epoch/segment)","worker_overflow":self.worker.overflowed(),"output_overflow":self.output.overflowed(),"capture_invariant_failure":self.invariant.load(Ordering::Acquire),"observer_requested_slot_bytes":self.worker.requested_slot_bytes()+self.output.requested_slot_bytes(),"worker_capacity":self.worker.capacity(),"output_capacity":self.output.capacity(),"module_ack":module_ack.as_ref().ok(),"module_ack_capture_error":module_ack.as_ref().err(),"scope":"bounded cfg(test) observers; pump includes complete operation, push includes actual conversion/SRC, not pure decoder/SRC CPU; snapshot allocations outside render/worker; no timing overhead subtraction"})
    }
}
#[derive(Clone, Copy)]
struct Event {
    ns: u64,
    kind: u8,
    data: [u64; 8],
}
struct Trace {
    began: Instant,
    events: Vec<Event>,
    overflow: bool,
    begin: Option<Instant>,
    resources: Option<(t::Limits, usize)>,
    decision: policy::Decision,
    source: pcm::StreamSpec,
    src_gate_b: bool,
    diagnostic: Option<Arc<DiagnosticCapture>>,
}
impl Trace {
    fn event(&mut self, kind: u8, data: [u64; 8]) {
        if let Some(capture) = &self.diagnostic {
            let mut fields = [0; 12];
            fields[1] = u64::from(kind);
            fields[2..10].copy_from_slice(&data);
            capture.output.record(fields);
        }
        if self.events.len() < self.events.capacity() {
            self.events.push(Event {
                ns: self.began.elapsed().as_nanos() as u64,
                kind,
                data,
            })
        } else {
            self.overflow = true
        }
    }
    fn report(
        &self,
        identity: pcm::Identity,
        continuity_only: bool,
    ) -> witness::Result<serde_json::Value> {
        let find = |k| {
            self.events
                .iter()
                .find(|e| e.kind == k && e.data[0] == 1)
                .map(|e| e.ns)
        };
        let write = find(3).ok_or("No successful native prefill")?;
        let start = find(5).ok_or("No successful native Start")?;
        let refill = find(6).ok_or("No successful native refill")?;
        let barrier = self
            .events
            .iter()
            .find(|e| e.kind == 1)
            .ok_or("No original initial barrier")?
            .ns;
        let prepared = self
            .events
            .iter()
            .find(|e| e.kind == 11)
            .ok_or("No original prepared/source-ready resource fence")?
            .ns;
        let intervals: Vec<_> = self
            .events
            .iter()
            .filter(|e| {
                e.kind == 4
                    && e.data[1] == 0
                    && e.ns >= start + 2_000_000_000
                    && e.ns < start + 12_000_000_000
            })
            .collect();
        let max = intervals
            .iter()
            .map(|e| e.data[2])
            .max()
            .unwrap_or(u64::MAX);
        let zero_alloc = intervals.iter().all(|e| e.data[3] == 0 && e.data[4] == 0);
        let successful = intervals.iter().all(|e| e.data[0] == 1);
        let close = find(9);
        let halts = self.events.iter().filter(|e| e.kind == 8).count();
        let (limits, native) = self.resources.ok_or("Actual transport resources missing")?;
        let clocks: Vec<_> = self
            .events
            .iter()
            .filter(|e| e.kind == 7)
            .map(|e| e.data[0])
            .collect();
        let advanced = clocks
            .first()
            .zip(clocks.last())
            .is_some_and(|(a, b)| b > a);
        let steady_clocks: Vec<_> = self
            .events
            .iter()
            .filter(|e| {
                e.kind == 10 && e.ns >= start + 2_000_000_000 && e.ns < start + 12_000_000_000
            })
            .collect();
        let consumed_delta = steady_clocks
            .first()
            .zip(steady_clocks.last())
            .map(|(a, b)| b.data[5].saturating_sub(a.data[5]))
            .unwrap_or(0);
        let src_resources = if self.src_gate_b {
            let plan = crate::processing::Plan::new(crate::processing::ConversionConfig {
                source: self.source,
                identity,
                output_rate: 48000,
                output_layout: pcm::Conventional::Stereo.layout(),
                encoding: pcm::Encoding::Float32,
                precision: self.decision.requested.precision,
                explicit_f64_stage: self.decision.requested.explicit_f64_stage,
                include_lfe: self.decision.requested.include_lfe,
                lossless_integer_decoder: true,
                ordinary_eq: false,
                phase: crate::processing::FramePhase::ZERO,
                slot_frames: limits.slot_frames,
                native_period_frames: limits.buffer_frames,
            })
            .map_err(|e| format!("Actual source-derived SRC resource plan: {e:?}"))?;
            let r = plan.resources();
            let (taps, state, scratch) = if self.source.rate == 48000 {
                (0, 0, 24672)
            } else if self.source.rate == 96000 {
                (512, 546864, 20736)
            } else {
                (256, 280624, 25568)
            };
            if plan.representation() != pcm::Representation::F32
                || r.src.taps != taps
                || r.filter_state_bytes != state
                || r.processing_scratch_bytes != scratch
            {
                return Err("Source-specific SRC resource descriptor mismatch".into());
            }
            Some(
                serde_json::json!({"kind":"off-render actual source/decision/Applied identity constructor descriptors; no second Pipeline or native allocation claim","source_rate":self.source.rate,"taps":r.src.taps,"SRC_scratch_included_bytes":r.src.scratch_bytes,"filter_state_bytes":r.filter_state_bytes,"processing_scratch_bytes":r.processing_scratch_bytes,"plan_pool_descriptor_bytes":r.prepared_pool_bytes,"worker_scratch_pool_bytes":32768,"conversion_native_staging_descriptor":r.staging.native_bytes,"conversion_prepared_staging_descriptor":r.staging.prepared_bytes}),
            )
        } else {
            None
        };
        let service_hold = !continuity_only
            && (intervals.len() < 900
                || max >= 10_000_000
                || !zero_alloc
                || !successful
                || self.src_gate_b && consumed_delta <= 470000);
        let report = serde_json::json!({"actual_source":format!("{:?}",self.source),"SRC_resources":src_resources,"steady_output_consumed_delta":consumed_delta,"actual_decision":format!("{:?}",self.decision),"first_prefill_ns":write,"native_start_ns":start,"first_refill_ns":refill,"barrier_ns":barrier,"trace_overflow":self.overflow,"trace_capacity":self.events.capacity(),"trace_reserved_bytes":self.events.capacity()*std::mem::size_of::<Event>(),"actual_slot_frames":limits.slot_frames,"actual_pool_charge_bytes":limits.prepared_bytes,"actual_pool_frame_capacity":limits.prepared_frame_capacity,"actual_native_staging_bytes":native,"continuity_only":continuity_only,"new_ten_second_window_claimed":!continuity_only,"steady_render_count":intervals.len(),"steady_render_max_wall_ns":max,"steady_render_all_success":successful,"steady_render_zero_rust_requests":zero_alloc,"service_screen_hold":service_hold,"original_clock_advanced":advanced,"halt_calls":halts,"consuming_close_success":close.is_some(),"events":self.events.iter().map(|e|serde_json::json!([e.ns,e.kind,e.data])).collect::<Vec<_>>()});
        if self.overflow
            || !(prepared < barrier && barrier < write && write < start && start < refill)
            || !advanced
            || close.is_none()
            || halts == 0
            || limits.slot_frames != 1200
            || limits.prepared_bytes != 326400
            || native != 19200
            || service_hold
        {
            return Err(format!("Detailed native screen HOLD: {report}"));
        }
        Ok(report)
    }
}
type Traces = Arc<Mutex<Vec<Trace>>>;
struct Device {
    inner: NativeDevice,
    trace: Trace,
    completed: Traces,
}
impl t::Device for Device {
    fn clock(&mut self) -> t::Result<(u64, u64)> {
        let r = self.inner.clock();
        if let Ok((p, f)) = r {
            self.trace.event(7, [p, f, 0, 0, 0, 0, 0, 0])
        }
        r
    }
    fn write(&mut self, n: usize, b: &[u8]) -> t::Result<()> {
        let r = self.inner.write(n, b);
        self.trace
            .event(3, [u64::from(r.is_ok()), n as u64, 0, 0, 0, 0, 0, 0]);
        r
    }
    fn halt(&mut self) -> t::Result<()> {
        let r = self.inner.halt();
        self.trace
            .event(8, [u64::from(r.is_ok()), 0, 0, 0, 0, 0, 0, 0]);
        r
    }
}
impl s::Output for Device {
    fn test_worker_probe(&self) -> Option<Arc<t::diagnostic_events::EventLog>> {
        self.trace.diagnostic.as_ref().map(|d| d.worker.clone())
    }
    fn test_transport_resources(&mut self, l: t::Limits, n: usize) {
        self.trace.resources = Some((l, n));
        if let Some(d) = &self.trace.diagnostic {
            if d.resources.set((l, n)).is_err() {
                d.invariant.store(true, Ordering::Release);
            }
        }
        self.trace.event(
            11,
            [
                l.slot_frames as u64,
                l.prepared_bytes as u64,
                n as u64,
                0,
                0,
                0,
                0,
                0,
            ],
        );
    }
    fn test_startup_observe(&mut self, stage: s::StartupObservation) {
        match stage {
            s::StartupObservation::BarrierPassed => self.trace.event(1, [0; 8]),
            s::StartupObservation::FirstRefill => self.trace.event(6, [1, 0, 0, 0, 0, 0, 0, 0]),
            s::StartupObservation::RenderBegin { frames, initial } => {
                self.trace.begin = Some(Instant::now());
                self.trace
                    .event(2, [initial as u64, frames as u64, 0, 0, 0, 0, 0, 0]);
                crate::performance_support::begin_interval();
            }
            s::StartupObservation::RenderEnd {
                frames,
                initial,
                successful,
                revision,
                submitted,
                consumed,
                ..
            } => {
                let (calls, bytes) = crate::performance_support::end_interval();
                let elapsed = self
                    .trace
                    .begin
                    .take()
                    .map(|t| t.elapsed().as_nanos() as u64)
                    .unwrap_or(u64::MAX);
                self.trace.event(
                    4,
                    [
                        successful as u64,
                        initial as u64,
                        elapsed,
                        calls,
                        bytes,
                        frames as u64,
                        submitted,
                        consumed,
                    ],
                );
                self.trace.event(12, [revision, 0, 0, 0, 0, 0, 0, 0]);
            }
            s::StartupObservation::ClockCursor {
                cursor,
                content,
                starvation,
                silence,
                padding,
                submitted,
                consumed,
                ..
            } => {
                self.trace.event(
                    10,
                    [
                        content, starvation, silence, padding, submitted, consumed, 0, 0,
                    ],
                );
                self.trace.event(
                    13,
                    [
                        cursor.source_frame,
                        cursor.output_frame,
                        cursor.physical_frame,
                        u64::from(cursor.ended),
                        cursor.identity.map_or(0, |i| i.output_epoch),
                        cursor.identity.map_or(0, |i| i.segment),
                        0,
                        0,
                    ],
                );
            }
        }
    }
    fn start(&mut self) -> t::Result<()> {
        let r = self.inner.start();
        self.trace.event(5, [r.is_ok() as u64, 0, 0, 0, 0, 0, 0, 0]);
        r
    }
    fn available(&mut self) -> t::Result<usize> {
        self.inner.available()
    }
    fn wait(&mut self, n: u32) -> t::Result<bool> {
        self.inner.wait(n)
    }
    fn close(mut self) -> t::Result<()> {
        let r = self.inner.close();
        self.trace.event(9, [r.is_ok() as u64, 0, 0, 0, 0, 0, 0, 0]);
        self.completed.lock().unwrap().push(self.trace);
        r
    }
}
struct Factory {
    inner: NativeFactory,
    completed: Traces,
    source_pair: Option<(u32, u8)>,
    diagnostic: Option<(std::path::PathBuf, DiagnosticStore)>,
}
impl s::OutputFactory for Factory {
    type Device = Device;
    fn open(
        self,
        spec: pcm::StreamSpec,
        settings: crate::settings::audio::AudioSettings,
        cancel: &s::Cancellation,
    ) -> Result<s::Opened<Device>, s::OpenFailure> {
        if let Some((rate, bits)) = self.source_pair {
            if spec.rate != rate
                || spec.layout != pcm::Conventional::Stereo.layout()
                || spec.native
                    != if bits == 0 {
                        pcm::NativeSample::F32
                    } else {
                        pcm::NativeSample::Integer(
                            pcm::IntegerSpec::new(32, bits, true, pcm::Alignment::Left).unwrap(),
                        )
                    }
            {
                return Err(s::OpenFailure {
                    primary: s::Fault::Transport(t::Error::IncompatibleTuple),
                    cleanup: None,
                    close: None,
                });
            }
        }
        let o = self.inner.open(spec, settings, cancel)?;
        let expected = policy::Tuple::new(
            48000,
            3,
            pcm::Encoding::Float32,
            policy::HeaderForm::Extensible,
        )
        .unwrap()
        .wire();
        // This additional witness guard can only refuse an actual NativeFactory
        // result. It supplies no positive compiler or startup qualification.
        if o.decision.endpoint.id != witness::ENDPOINT
            || o.decision.mode != policy::Mode::Shared
            || o.decision.wire != expected
            || o.period_frames != 480
            || o.buffer_frames != 2400
        {
            let mut d = o.device;
            let cleanup = t::Device::halt(&mut d).err();
            let close = s::Output::close(d).err();
            return Err(s::OpenFailure {
                primary: s::Fault::Transport(t::Error::IncompatibleTuple),
                cleanup,
                close,
            });
        }
        let diagnostic = self.diagnostic.map(|(root, store)| {
            let began = Instant::now();
            let d = Arc::new(DiagnosticCapture {
                began,
                root,
                source: spec,
                decision: o.decision.clone(),
                output: Arc::new(t::diagnostic_events::EventLog::new_at(
                    t::diagnostic_events::CAPACITY,
                    began,
                )),
                worker: Arc::new(t::diagnostic_events::EventLog::new_at(
                    t::diagnostic_events::CAPACITY,
                    began,
                )),
                resources: OnceLock::new(),
                invariant: AtomicBool::new(false),
            });
            *store.lock().unwrap() = Some(d.clone());
            d
        });
        let mut trace = Trace {
            began: diagnostic.as_ref().map_or_else(Instant::now, |d| d.began),
            events: Vec::with_capacity(32768),
            overflow: false,
            begin: None,
            resources: None,
            decision: o.decision.clone(),
            source: spec,
            src_gate_b: self.source_pair.is_some(),
            diagnostic,
        };
        trace.event(0, [0; 8]);
        Ok(s::Opened {
            device: Device {
                inner: o.device,
                trace,
                completed: self.completed,
            },
            decision: o.decision,
            period_frames: o.period_frames,
            buffer_frames: o.buffer_frames,
        })
    }
}
pub(crate) fn main() {
    main_for(witness::WitnessCampaign::Identity48)
}
pub(crate) fn main_gate_b() {
    main_for(witness::WitnessCampaign::SrcRemaining)
}
pub(crate) fn main_common_f32() {
    main_for(witness::WitnessCampaign::CommonF32)
}
pub(crate) fn main_diagnostic() {
    main_for(witness::WitnessCampaign::Src96Diagnostic)
}
fn main_for(campaign: witness::WitnessCampaign) {
    let result = (|| -> witness::Result<()> {
        let Some(fixtures) = witness::cli(if campaign == witness::WitnessCampaign::CommonF32 {
            "--run-common-f32-native"
        } else if campaign == witness::WitnessCampaign::Src96Diagnostic {
            "--run-gate-b-diagnostic"
        } else if matches!(
            campaign,
            witness::WitnessCampaign::SrcGateB | witness::WitnessCampaign::SrcRemaining
        ) {
            "--run-gate-b-native"
        } else {
            "--run-gate-a-native"
        })?
        else {
            return Ok(());
        };
        unsafe { crate::playback::runtime::initialize() };
        if matches!(
            campaign,
            witness::WitnessCampaign::CommonF32
                | witness::WitnessCampaign::Src96Diagnostic
                | witness::WitnessCampaign::SrcRemaining
        ) {
            witness::module_handshake()?;
        }
        // Query-only endpoint/mix preflight after codec admission, before workers.
        {
            let mut q = crate::platform::output_query::QueryEndpoint::open(None, 0)
                .map_err(|e| format!("Preflight endpoint: {e:?}"))?;
            let mix = q
                .mix_format()
                .map_err(|e| format!("Preflight mix: {e:?}"))?;
            let expected = policy::Tuple::new(
                48000,
                3,
                pcm::Encoding::Float32,
                policy::HeaderForm::Extensible,
            )
            .unwrap()
            .wire();
            if q.key().id != witness::ENDPOINT || mix != expected {
                return Err("Read-only endpoint/mix mismatch; zero output opens".into());
            }
            println!(
                "Gate A read-only preflight: endpoint={} mix={mix:?}; no stream initialized",
                q.key().id
            );
        }
        let traces: Traces = Arc::new(Mutex::new(Vec::with_capacity(5)));
        let construct = traces.clone();
        let diagnostic: DiagnosticStore = Arc::new(Mutex::new(None));
        let construct_diagnostic = diagnostic.clone();
        let mut collected = 0;
        witness::run_for(
            campaign,
            fixtures,
            true,
            move |paths| {
                let completed = construct.clone();
                let capture_setup = if matches!(
                    campaign,
                    witness::WitnessCampaign::CommonF32
                        | witness::WitnessCampaign::Src96Diagnostic
                        | witness::WitnessCampaign::SrcRemaining
                ) {
                    // A pre-open failure must never export the previous case's trace.
                    *construct_diagnostic.lock().unwrap() = None;
                    Some((paths.root().to_path_buf(), construct_diagnostic.clone()))
                } else {
                    None
                };
                let source_pair = if campaign == witness::WitnessCampaign::CommonF32 {
                    match paths.root().file_name().and_then(|v| v.to_str()) {
                        Some("f32-identity-continuity") => Some((48000, 0)),
                        Some("f32-src441-dense32") => Some((44100, 0)),
                        _ => {
                            return Err(std::io::Error::other(
                                "Unknown finite common F32 case root",
                            ));
                        }
                    }
                } else if campaign != witness::WitnessCampaign::Identity48 {
                    match paths.root().file_name().and_then(|v| v.to_str()) {
                        Some("src96-default" | "src96-dense32") => Some((96000, 24)),
                        Some("src441-default" | "src441-dense32") => Some((44100, 16)),
                        _ => return Err(std::io::Error::other("Unknown finite Gate B case root")),
                    }
                } else {
                    None
                };
                let factory: PlaybackFactory = Box::new(move |engine, request| {
                    let completed = completed.clone();
                    let capture_setup = capture_setup.clone();
                    DevicePlayback::with_output_factory(
                        engine,
                        request.endpoint,
                        Box::new(move |endpoint, generation| {
                            let (inner, signals) = NativeFactory::new(
                                match endpoint {
                                    EndpointPolicy::Default => None,
                                    EndpointPolicy::Pinned(id) => Some(id.clone()),
                                },
                                generation,
                            )?;
                            Ok((
                                crate::platform::output_events::Factory::wrap(Factory {
                                    inner,
                                    completed: completed.clone(),
                                    source_pair,
                                    diagnostic: capture_setup.clone(),
                                }),
                                signals,
                            ))
                        }),
                    )
                });
                Application::spawn_inner(Some(paths), Some(factory))
            },
            move |snapshot, phase| {
                if phase != witness::ObservationPhase::ValidateFinal {
                    return Ok(diagnostic.lock().unwrap().as_ref().map(|d|d.raw()).unwrap_or_else(||serde_json::json!({"actual_output_opened":false,"raw_unavailable":"No diagnostic NativeDevice capture was created"})));
                }
                if let Some(d) = diagnostic.lock().unwrap().as_ref() {
                    if d.output.overflowed()
                        || d.worker.overflowed()
                        || d.invariant.load(Ordering::Acquire)
                    {
                        return Err("Diagnostic trace incomplete/overflow; original service qualification not granted".into());
                    }
                }
                let snapshot = snapshot.ok_or("No actual stopped snapshot for qualification")?;
                let rows = traces.lock().unwrap();
                if rows.len() != collected + 1 {
                    return Err(format!(
                        "Expected exactly one new original output close: {} vs {}",
                        rows.len(),
                        collected + 1
                    ));
                }
                let identity = snapshot
                    .eq
                    .applied
                    .as_ref()
                    .ok_or("No actual Applied identity after Stop")?
                    .key
                    .identity;
                let continuity_only =
                    campaign == witness::WitnessCampaign::CommonF32 && collected == 0;
                let result = rows[collected].report(identity, continuity_only);
                collected += 1;
                result
            },
        )
    })();
    if let Err(e) = result {
        eprintln!("Gate A detailed native witness HOLD: {e}");
        std::process::exit(1)
    }
}
