//! Original Application owner loop, real writer/compiler, wall-paced synthetic
//! native-write endpoints. No device/startup/scheduler admission is established.
use super::*;
use std::time::{Duration, Instant};
// Exact normal 480/2400 component author seal; test-only admission. Native
// startup/overhead/phase review is separate and production remains closed.
const NORMAL_RENDER_ALLOWANCE_NS: Option<u64> = Some(4_944_800);

struct LongInput {
    segment: worker::Segment,
    at: u64,
    data: [f64; 1024],
}
impl Source for LongInput {
    fn decode_generation(&self) -> u64 {
        1
    }
    fn read(&mut self, identity: pcm::Identity) -> Result<worker::Read<'_>, t::SourceFault> {
        assert_eq!(identity, self.segment.identity);
        let total = self.segment.spec.exact_presentation_total.unwrap();
        if self.at == total {
            return Ok(worker::Read::VerifiedEnd {
                source_end: self.at,
            });
        }
        let start = self.at;
        let frames = (total - self.at).min(512) as usize;
        self.at += frames as u64;
        Ok(worker::Read::Chunk(crate::processing::Input {
            samples: crate::processing::NativeSamples::F64(pcm::Samples::Interleaved(
                &self.data[..2 * frames],
            )),
            frames,
            source_start: start,
            spec: self.segment.spec,
            identity,
        }))
    }
    fn seek(&mut self, _: worker::SourceFence, at: u64) -> Result<(), t::SourceFault> {
        self.at = at;
        Ok(())
    }
    fn retire(&mut self) -> Result<(), t::SourceFault> {
        Ok(())
    }
}
struct LongFactory;
impl Provider for LongFactory {
    fn validate(&mut self, _: &worker::Segment) -> Result<(), t::SourceFault> {
        Ok(())
    }
    fn pin(&mut self, _: &worker::Segment) -> Result<Box<dyn worker::Lease>, t::SourceFault> {
        Ok(Box::new(Pin))
    }
    fn open(
        &mut self,
        segment: &worker::Segment,
        _: t::Cancellation,
    ) -> Result<Box<dyn Source>, t::SourceFault> {
        Ok(Box::new(LongInput {
            segment: segment.clone(),
            at: 0,
            data: [0.125; 1024],
        }))
    }
}
// Fixed-capacity observations on the existing synthetic feeder thread only.
struct PhaseStep {
    expected: Instant,
    woke: Instant,
    service_begin: Instant,
    service_end: Instant,
    frames_begin: u64,
    frames_end: u64,
    before: (render::TopologyProgress, render::TopologyProgress),
    after: (render::TopologyProgress, render::TopologyProgress),
}
fn progress_json(p: render::TopologyProgress) -> serde_json::Value {
    serde_json::json!({"revision":p.revision.map(|r|r.get()),"phase":format!("{:?}",p.phase),
        "replay":p.replayed_frames,"guard":p.guard_frames,"fade":p.fade_frames,
        "restore":p.restore_frames,"recovery":p.recovery_frames})
}
fn delta_json(
    before: render::TopologyProgress,
    after: render::TopologyProgress,
) -> serde_json::Value {
    if before.revision != after.revision {
        return serde_json::Value::Null;
    }
    serde_json::json!({"replay":i64::from(after.replayed_frames)-i64::from(before.replayed_frames),
        "guard":i64::from(after.guard_frames)-i64::from(before.guard_frames),
        "fade":i64::from(after.fade_frames)-i64::from(before.fade_frames),
        "restore":i64::from(after.restore_frames)-i64::from(before.restore_frames),
        "recovery":i64::from(after.recovery_frames)-i64::from(before.recovery_frames)})
}
pub(super) struct Paced {
    worker: worker::Worker<LongFactory>,
    renderer: t::Renderer,
    control: Arc<t::Control>,
    out: Output,
    next: Instant,
    origin: Instant,
    steps: Vec<PhaseStep>,
    wakes: Vec<u64>,
    native: Vec<(Instant, c::DspRevision, u64, render::TopologyProgress)>,
}
impl Paced {
    pub(super) fn step(&mut self) -> Instant {
        let expected = self.next;
        std::thread::sleep(self.next.saturating_duration_since(Instant::now()));
        let woke = Instant::now();
        assert!(self.wakes.len() < 256);
        self.wakes
            .push(woke.saturating_duration_since(self.next).as_nanos() as u64);
        self.next += Duration::from_millis(10);
        for _ in 0..32 {
            self.worker.pump(&worker::Monotonic::default()).unwrap();
        }
        let service_begin = Instant::now();
        let frames_begin = self.out.frames;
        let before = self.renderer.dsp().unwrap().topology_progress();
        self.renderer
            .service(&mut self.out, 480, pcm::Gain::new(1.0, false).unwrap())
            .unwrap();
        let at = Instant::now();
        let after = self.renderer.dsp().unwrap().topology_progress();
        assert!(self.steps.len() < 256, "fixed phase trace capacity");
        self.steps.push(PhaseStep {
            expected,
            woke,
            service_begin,
            service_end: at,
            frames_begin,
            frames_end: self.out.frames,
            before,
            after,
        });
        let (_, accepted) = after;
        if let Some(revision) = accepted.revision
            && (accepted.guard_frames > 0 || accepted.fade_frames > 0)
            && !self.native.iter().any(|event| event.1 == revision)
        {
            assert!(self.native.len() < 16);
            self.native.push((at, revision, self.out.frames, accepted));
        }
        at
    }
    pub(super) fn close(mut self) {
        self.control.request(2).unwrap();
        self.renderer.quiesce(&mut self.out).unwrap();
        self.worker.retire().unwrap();
        self.renderer.finish_source_retirement(true).unwrap();
    }
}
pub(super) fn snapshot(ctx: &EqCompileContext) -> crate::playback::device::DeviceSnapshot {
    use crate::playback::device::{
        DeviceSnapshot, DeviceState, EndpointPolicy, OutputInfo, OutputMode,
    };
    DeviceSnapshot {
        generation: 1,
        source_session: 1,
        duration_frames: Some(480_000),
        source_sample_rate: 48000,
        device_generation: 1,
        state: DeviceState::Playing,
        position_frames: 0,
        played_position_frames: 0,
        requested_position_frames: None,
        preparation: None,
        seek_available: true,
        clock_available: true,
        output_stop_acknowledged: false,
        worker_completed: false,
        failure: None,
        teardown_failure: None,
        output: Some(Arc::new(OutputInfo {
            requested_mode: OutputMode::Shared,
            actual_mode: OutputMode::Shared,
            endpoint_id: "I factory synthetic output".into(),
            endpoint_policy: EndpointPolicy::Default,
            format: crate::playback::conversion::AudioFormat::float32(48000, 2, 3),
            buffer_frames: ctx.negotiated.unwrap().buffer_frames as u32,
            period_frames: 480,
        })),
        silent_frames: 0,
        starvation_frames: 0,
        padding_frames: 0,
        submitted_content_frames: 0,
    }
}
pub(super) fn start(sandbox: &Sandbox) -> (Owner, Paced, Arc<EqCompileContext>) {
    start_document(sandbox, document())
}
fn start_document(sandbox: &Sandbox, doc: c::EqDocument) -> (Owner, Paced, Arc<EqCompileContext>) {
    start_document_count(sandbox, doc, 32)
}
fn start_document_count(
    sandbox: &Sandbox,
    doc: c::EqDocument,
    count: usize,
) -> (Owner, Paced, Arc<EqCompileContext>) {
    start_document_count_total(sandbox, doc, count, 480_000)
}
fn start_document_count_total(
    sandbox: &Sandbox,
    doc: c::EqDocument,
    count: usize,
    total: u64,
) -> (Owner, Paced, Arc<EqCompileContext>) {
    start_document_count_total_slot(sandbox, doc, count, total, 512)
}
fn start_document_count_total_slot(
    sandbox: &Sandbox,
    mut doc: c::EqDocument,
    count: usize,
    total: u64,
    slot: usize,
) -> (Owner, Paced, Arc<EqCompileContext>) {
    let (_, mut ready_facts) = actual_ready(1);
    ready_facts.buffer_frames = 2400;
    ready_facts.spec.exact_presentation_total = Some(total);
    // Bind technical and loudness snapshot identity to the same synthetic total.
    let mut captured = context(1, -7.0).captured().clone();
    captured.source.stream.total_frames = Some(total);
    captured.snapshot.as_mut().unwrap().source = captured.source.clone();
    let provider =
        crate::playback::session::source::Owner::new(NoReads, crate::playback::runtime::get());
    let capture = provider.bind_loudness(1, captured).unwrap();
    ready_facts.dsp_facts = Some(Arc::new(crate::playback::session::source::DspFacts {
        seek_supported:true,
        loudness: Some(capture),
        inspection_header: None,
        expected_runtime_policy: None,
    }));
    let ctx =
        Arc::new(EqCompileContext::from_ready(&ready_facts, NonZeroU64::new(1).unwrap()).unwrap());
    while doc.active_profile().unwrap().points.as_slice().len() < count {
        doc = doc
            .apply_action(&c::ProfileAction::AddPoint {
                profile: doc.active_profile_id,
            })
            .unwrap();
    }
    let mut owner = owner(sandbox, doc);
    install(&mut owner, EqSegmentRole::Current, ctx.clone());
    let (writer, mut renderer, control) = t::transport(
        &ready_facts.decision,
        t::Fence {
            epoch: 1,
            device: 1,
            session: 1,
            settings: 1,
        },
        slot,
        ready_facts.buffer_frames,
    )
    .unwrap();
    owner.eq_runtime.compiler.lane = Some(renderer.reserve_dsp(pcm::Precision::F64).unwrap());
    owner.eq_runtime.compiler.lane_epoch = NonZeroU64::new(1);
    let mut worker = worker::Worker::new(LongFactory, writer);
    worker.set_period_guard(480).unwrap();
    worker
        .start(
            worker::Segment {
                spec: ready_facts.spec,
                identity: ready_facts.identity,
                decision: ready_facts.decision,
                membership_revision: 1,
                query_revision: 1,
                lossless_integer: false,
                decode_generation: 1,
            },
            None,
        )
        .unwrap();
    let token = owner
        .eq_prepare_saved_segment(EqSegmentRole::Current)
        .unwrap();
    ready(&mut owner, token);
    owner.eq_submit_output(QualifiedLiveAdmission(())).unwrap();
    owner
        .eq_runtime
        .compiler
        .ready
        .as_mut()
        .unwrap()
        .prepared
        .require_ordinary_scalar_cost()
        .unwrap();
    owner
        .eq_submit_prepared(QualifiedLiveAdmission(()))
        .unwrap();
    let origin = Instant::now();
    let mut paced = Paced {
        worker,
        renderer,
        control,
        out: Output {
            rate: 48000,
            frames: 0,
            fail: false,
        },
        next: origin,
        origin,
        steps: Vec::with_capacity(256),
        wakes: Vec::with_capacity(256),
        native: Vec::with_capacity(16),
    };
    for _ in 0..8 {
        paced.step();
        service(&mut owner);
    }
    assert!(owner.view.eq.applied.is_some());
    assert!(owner.eq_live_admission().is_none());
    (owner, paced, ctx)
}
pub(super) fn event(
    trace: &admission::TestQualification,
    token: c::OperationToken,
    kind: &str,
) -> Option<admission::TimingEvent> {
    trace
        .events
        .lock()
        .unwrap()
        .iter()
        .find(|e| e.token == token && e.kind == kind)
        .cloned()
}
fn drive_until(paced: &mut Paced, mut test: impl FnMut(&Paced) -> bool) {
    let end = Instant::now() + Duration::from_secs(5);
    while !test(paced) {
        assert!(
            Instant::now() < end,
            "paced original owner endpoint timed out"
        );
        paced.step();
    }
}
fn public_ready(app: &Application, revision: c::DocumentRevision) -> ApplicationSnapshot {
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(snapshot) = app.snapshot()
            && snapshot.eq.saved.revision == revision
            && snapshot.eq.desired.revision == revision
        {
            return snapshot;
        }
        assert!(Instant::now() < end, "public snapshot readiness timed out");
        std::thread::yield_now();
    }
}
fn action(
    app: &Application,
    revision: c::DocumentRevision,
    value: f64,
) -> (c::OperationToken, Instant, Instant) {
    let saved = public_ready(app, revision);
    let profile = saved.eq.saved.active_profile().unwrap();
    let start = Instant::now();
    let token = app
        .try_eq_action(
            c::ProfileAction::SetPoint {
                profile: profile.id,
                point: profile.points.as_slice()[0].id,
                field: c::PointField::Gain,
                value,
            },
            saved.eq.desired.revision,
        )
        .unwrap();
    (token, start, Instant::now())
}
fn measure(
    paced: &mut Paced,
    trace: &admission::TestQualification,
    token: c::OperationToken,
    start: Instant,
    admitted: Instant,
    label: &str,
) -> serde_json::Value {
    let mut endpoint = None;
    drive_until(paced, |paced| {
        let Some(submitted) = event(trace, token, "submitted") else {
            return false;
        };
        let key = submitted.key.unwrap();
        if let Some((at, _, end, accepted)) = paced
            .native
            .iter()
            .find(|event| event.1 == key.dsp_revision)
        {
            endpoint = Some((*at, key, *end, *accepted));
            true
        } else {
            false
        }
    });
    let (native, key, native_end, progress) = endpoint.unwrap();
    let saved = event(trace, token, "saved_ack").unwrap();
    let prepared = event(trace, token, "prepared").unwrap();
    let submitted = event(trace, token, "submitted").unwrap();
    let publication = event(trace, token, "publication_begin").unwrap();
    assert_eq!(prepared.key.as_ref(), Some(&key));
    assert_eq!(saved.document, Some(key.document_revision));
    assert!(
        saved.at <= prepared.at
            && prepared.at <= publication.at
            && publication.at <= submitted.at
            && publication.at <= native
    );
    assert_eq!(key.identity.output_epoch, 1);
    let started_frames = u64::from(progress.guard_frames) + u64::from(progress.fade_frames);
    assert!(started_frames > 0 && started_frames <= 480);
    assert_eq!(progress.restore_frames, 0);
    let phase = if progress.guard_frames > 0 {
        "Guard"
    } else {
        "Fade"
    };
    let elapsed = |a: &str, b: &str| {
        let a = event(trace, token, a).unwrap();
        let b = event(trace, token, b).unwrap();
        b.at.duration_since(a.at).as_nanos() as u64
    };
    let breakdown = serde_json::json!({
        "command_to_save_submit_ns":event(trace, token, "save_submit").unwrap().at.duration_since(admitted).as_nanos() as u64,
        "writer_queue_ns":elapsed("save_submit", "writer_begin"),
        "writer_work_ns":elapsed("writer_begin", "writer_end"),
        "writer_completion_to_taken_ns":elapsed("writer_end", "writer_taken"),
        "writer_taken_to_saved_ns":elapsed("writer_taken", "saved_ack"),
        "saved_to_compile_queue_ns":elapsed("saved_ack", "compile_queued"),
        "compiler_queue_ns":elapsed("compile_queued", "compile_begin"),
        "compiler_work_ns":elapsed("compile_begin", "compile_end"),
        "compiler_completion_to_taken_ns":elapsed("compile_end", "completion_taken"),
        "completion_to_prepared_ns":elapsed("completion_taken", "prepared"),
        "prepared_to_publication_ns":elapsed("prepared", "publication_begin"),
        "publication_to_acceptance_ns":native.duration_since(publication.at).as_nanos() as u64
    });
    serde_json::json!({"breakdown":breakdown,"case":label,"token":token.get(),"key":format!("{key:?}"),
        "command_call_ns":admitted.duration_since(start).as_nanos() as u64,
        "command_to_saved_ack_ns":saved.at.duration_since(admitted).as_nanos() as u64,
        "command_to_native_start_ns":native.duration_since(admitted).as_nanos() as u64,
        "prepared_to_native_start_ns":native.duration_since(prepared.at).as_nanos() as u64,
        "publication_call_to_native_start_ns":native.duration_since(publication.at).as_nanos() as u64,
        "publication_call_ns":submitted.at.duration_since(publication.at).as_nanos() as u64,
        "native_start_frame":native_end-started_frames,"first_phase":phase,
        "native_write_end_frame":native_end,"accepted_guard_frames":progress.guard_frames,
        "accepted_fade_frames":progress.fade_frames,"document_revision":key.document_revision.get(),
        "endpoint":"successful synthetic native write observed at service return",
        "engineering_target_ns":100_000_000_u64,"within_engineering_target":native.duration_since(admitted)<=Duration::from_millis(100)})
}

#[test]
#[ignore = "Explicit optimized paced original-owner timing only"]
fn original_application_loop_qualified_factory_command_to_native_guard() {
    let render_ns = NORMAL_RENDER_ALLOWANCE_NS
        .expect("Await R normal P480/B2400 qualification; helper1056 is not a substitute");
    let sandbox = Sandbox::new("eq-paced-factory");
    let (mut owner, mut paced, ctx) = start(&sandbox);
    let trace = admission::TestQualification::new(&owner, snapshot(&ctx), render_ns);
    owner.eq_runtime.compiler.timing_qualification = Some(trace.clone());
    let initial_revision = owner.view.eq.saved.revision;
    owner.publish();
    let app = app(&owner);
    let join = std::thread::Builder::new()
        .name("kouphonic-application".into())
        .spawn(move || owner.run())
        .unwrap();
    let measured = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut revision = initial_revision;
        let mut cases = Vec::new();
        for (label, value) in [("first_live_edit", -0.25), ("next_after_prior_applied", -0.5)] {
            let (token, start, admitted) = action(&app, revision, value);
            trace.note_at("admission_call_begin", token, None, None, start);
            trace.note_at("admission_call_end", token, None, None, admitted);
            cases.push(measure(&mut paced, &trace, token, start, admitted, label));
            let submitted = event(&trace, token, "submitted").unwrap().key.unwrap();
            drive_until(&mut paced, |_| {
                app.snapshot()
                    .and_then(|snapshot| snapshot.eq.applied)
                    .is_some_and(|applied| applied.key == submitted)
            });
            app.try_take_eq_result(token).unwrap().unwrap();
            revision = submitted.document_revision;
        }
        cases
    }));
    let wake_max = paced.wakes.iter().max().copied().unwrap_or(0);
    let origin = paced.origin;
    let steps = std::mem::take(&mut paced.steps);
    let closed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| paced.close()));
    app.request_close();
    join.join().unwrap();
    let cases = measured.unwrap_or_else(|panic| std::panic::resume_unwind(panic));
    closed.unwrap_or_else(|panic| std::panic::resume_unwind(panic));
    let snapshot = app.snapshot().unwrap();
    assert!(snapshot.shutdown_error.is_none(), "{:?}", snapshot.shutdown_error);
    let events = trace.events.lock().unwrap();
    // One clock origin for control, original compiler, Application and renderer.
    let ns = |at: Instant| at.duration_since(origin).as_nanos() as u64;
    let phase_steps = steps.iter().enumerate().map(|(index, s)| serde_json::json!({
        "index":index,"expected_ns":ns(s.expected),"wake_ns":ns(s.woke),
        "service_begin_ns":ns(s.service_begin),"service_end_ns":ns(s.service_end),
        "frame_begin":s.frames_begin,"frame_end":s.frames_end,
        "staged_before":progress_json(s.before.0),"accepted_before":progress_json(s.before.1),
        "staged_after":progress_json(s.after.0),"accepted_after":progress_json(s.after.1),
        "staged_delta_same_revision":delta_json(s.before.0,s.after.0),
        "accepted_delta_same_revision":delta_json(s.before.1,s.after.1)
    })).collect::<Vec<_>>();
    let owner_turns = trace
        .owner_turns
        .lock()
        .unwrap()
        .iter()
        .map(|t| {
            serde_json::json!({
                "begin_ns":ns(t[0]),"eq_begin_ns":ns(t[1]),"eq_end_ns":ns(t[2]),
                "wait_begin_ns":ns(t[3]),"wait_end_ns":ns(t[4])
            })
        })
        .collect::<Vec<_>>();
    let ordered = events.iter().map(|e| serde_json::json!({
        "kind":e.kind,"token":e.token.get(),"at_ns":e.at.duration_since(origin).as_nanos() as u64
    })).collect::<Vec<_>>();
    let report = serde_json::json!({"phase_trace":phase_steps,"owner_turns":owner_turns,
        "origin":"same-process Instant immediately before paced warmup; no cross-process clock splice",
        "observer_bounds":{"phase_steps":256,"owner_turns":256,"control_events":128},
        "diagnostic_scope":"Two sequential live edits; each fully applied before the next edit is admitted",
        "ordered_timing_events":ordered,"cases":cases,"wake_lateness_max_ns":wake_max,
        "geometry":{"rate":48000,"period":480,"buffer":2400,"slot":512,"sections":32,"precision":"F64","output":"Float32"},
        "original_application_owner_run":true,"application_poll_ms":20,"render_paced_ms":10,
        "original_application_join":true,"physical_native":false,
        "startup_qualified":false,"production_admission":"HOLD"});
    eprintln!("PACED_FACTORY_RECEIPT {report}");
    if let Some(path) = std::env::var_os("KOUPHONIC_FACTORY_TIMING_OUTPUT") {
        write_paced_receipt(path, &report);
    }
}

fn write_paced_receipt(path: std::ffi::OsString, report: &serde_json::Value) {
    use std::io::Write;
    let installation = std::env::current_exe().unwrap();
    let data = installation.parent().unwrap().join("data");
    let path = std::path::PathBuf::from(path);
    assert_eq!(path.parent(), Some(data.as_path()));
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .unwrap()
        .write_all(&serde_json::to_vec_pretty(report).unwrap())
        .unwrap();
}

#[path = "eq_capacity_evidence.rs"]
mod capacity_evidence;

#[path = "eq_live_reservation.rs"]
mod reservation;
