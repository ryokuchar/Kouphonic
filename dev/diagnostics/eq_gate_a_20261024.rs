//! GPL-3.0-only. Gate A original-main, real FLAC, fake output; never WASAPI/GUI.
//! Provisional startup scope only. No injected Ready or admission constructor.
use super::*;
use crate::{
    pcm,
    playback::{output_policy as policy, session as s, typed_transport as t},
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
#[path = "support/gate_a_output_20261024.rs"]
mod output;

fn wait<T>(label: &str, mut get: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(v) = get() {
            return v;
        }
        assert!(Instant::now() < end, "Gate A {label} timed out");
        thread::sleep(Duration::from_millis(1));
    }
}
struct Case {
    app: Option<Application>,
    root: PathBuf,
    trace: Arc<output::Trace>,
    source: Vec<u8>,
    path: PathBuf,
}
impl Case {
    fn view(&self, p: impl Fn(&ApplicationSnapshot) -> bool) -> ApplicationSnapshot {
        self.view_with_timeout(p, Duration::from_secs(20))
    }
    fn view_with_timeout(
        &self,
        p: impl Fn(&ApplicationSnapshot) -> bool,
        timeout: Duration,
    ) -> ApplicationSnapshot {
        let began = Instant::now();
        let mut last = None;
        loop {
            if let Some(v) = self.app.as_ref().unwrap().snapshot() {
                if p(&v) {
                    return v;
                }
                let import_failed = v.import.request_id > 0
                    && v.import.retired
                    && v.import.errors > 0
                    && v.count == 0
                    && v.playback.is_none();
                let playback_failed = v.playback.as_ref().is_some_and(|p| {
                    p.worker_completed
                        && p.output_stop_acknowledged
                        && (p.failure.is_some() || p.teardown_failure.is_some())
                });
                if import_failed || playback_failed {
                    let detail = format!("{v:#?}");
                    fs::write(self.root.join("failed-snapshot.txt"), &detail).unwrap();
                    panic!("Original Application terminal failure: {detail}");
                }
                last = Some(v);
            }
            if began.elapsed() > timeout {
                let detail = format!("{last:#?}");
                fs::write(self.root.join("failed-snapshot.txt"), &detail).unwrap();
                panic!("Original Application snapshot timed out: {detail}");
            }
            thread::sleep(Duration::from_millis(1));
        }
    }
    fn command(&self, c: impl Fn() -> Command) {
        wait("command", || {
            match self.app.as_ref().unwrap().try_command(c()) {
                Ok(()) => Some(()),
                Err(CommandAdmission::Busy | CommandAdmission::Full) => None,
                Err(e) => panic!("{e:?}"),
            }
        });
    }
    fn save(&self, a: c::ProfileAction) -> c::DocumentRevision {
        let rev = self.view(|_| true).eq.saved.revision;
        let token = wait("save", || {
            match self.app.as_ref().unwrap().try_eq_action(a.clone(), rev) {
                Ok(t) => Some(t),
                Err(CommandAdmission::Busy | CommandAdmission::Full) => None,
                Err(e) => panic!("{e:?}"),
            }
        });
        let result = wait("saved result", || {
            match self.app.as_ref().unwrap().try_take_eq_result(token) {
                Ok(v) => v,
                Err(CommandAdmission::Busy) => None,
                Err(e) => panic!("{e:?}"),
            }
        });
        assert!(
            matches!(
                result.phase,
                EqOperationPhase::Saved | EqOperationPhase::NoChange
            ),
            "{result:?}"
        );
        let revision = result.document_revision.unwrap();
        self.view(|v| v.eq.saved.revision == revision);
        revision
    }
    fn finish(mut self, unsafe_cleanup: bool) {
        self.trace.freeze.store(false, Ordering::Release);
        let saved = self.view(|_| true).eq.saved.clone();
        let app = self.app.take().unwrap();
        app.request_close();
        wait("original Application completion", || {
            app.is_finished().then_some(())
        });
        let result = app.join();
        assert_eq!(result.is_err(), unsafe_cleanup, "{result:?}");
        assert_eq!(fs::read(&self.path).unwrap(), self.source);
        let persisted: Settings =
            serde_json::from_slice(&fs::read(self.root.join("data/settings.json")).unwrap())
                .unwrap();
        assert_eq!(
            &persisted.eq,
            saved.as_ref(),
            "durable Saved changed during playback/retirement"
        );
        let stats = self.trace.sessions.lock().unwrap();
        for s in stats.iter() {
            let s = s.lock().unwrap();
            assert_eq!(s.closes, 1);
            assert!(s.halts > 0);
        }
        let paths =
            crate::storage::AppPaths::from_executable(&self.root.join("Kouphonic-test.exe"))
                .unwrap();
        let g = crate::ownership::InstallationGuard::acquire(&paths).unwrap();
        drop(g);
    }
}
impl Drop for Case {
    fn drop(&mut self) {
        self.trace.freeze.store(false, Ordering::Release);
        if let Some(app) = self.app.take() {
            app.request_close();
            let result = app.join();
            fs::write(self.root.join("drop-cleanup.json"), serde_json::to_vec_pretty(&serde_json::json!({"original_application_join_returned":true,"result":format!("{result:?}"),"scope":"panic/Drop cleanup only; successful Case::finish is separate"})).unwrap()).unwrap();
        }
    }
}
fn profile(kind: &str) -> c::EqDocument {
    let mut d = c::EqDocument::default();
    let id = d.active_profile_id;
    let mut actions = Vec::new();
    if kind == "preamp16" || kind == "dense32" {
        actions.push(c::ProfileAction::SetPreamp {
            profile: id,
            branch: c::PreampBranch::WithoutGain,
            value: c::PreampDb::new(-6.).unwrap(),
        });
    }
    if kind == "applied24" {
        actions.push(c::ProfileAction::SetPreamp {
            profile: id,
            branch: c::PreampBranch::Applied,
            value: c::PreampDb::new(2.).unwrap(),
        });
    }
    if kind == "suppression24" {
        actions.push(c::ProfileAction::SetSuppression {
            profile: id,
            enabled: true,
        });
    }
    for a in actions {
        d = d.apply_action(&a).unwrap();
    }
    if kind == "dense32" || kind == "unsafe32" {
        for _ in 0..32 {
            d = d
                .apply_action(&c::ProfileAction::AddPoint { profile: id })
                .unwrap();
        }
        let ids: Vec<_> = d
            .active_profile()
            .unwrap()
            .points
            .as_slice()
            .iter()
            .map(|p| p.id)
            .collect();
        for (i, point) in ids.into_iter().enumerate() {
            for (field, value) in [
                (c::PointField::Frequency, 1000. + 20. * i as f64),
                (
                    c::PointField::Gain,
                    if kind == "unsafe32" { 24.0 } else { -0.25 },
                ),
                (c::PointField::Q, 0.707),
            ] {
                d = d
                    .apply_action(&c::ProfileAction::SetPoint {
                        profile: id,
                        point,
                        field,
                        value,
                    })
                    .unwrap();
            }
        }
        d = d
            .apply_action(&c::ProfileAction::SetEqEnabled {
                profile: id,
                enabled: true,
            })
            .unwrap();
        if kind == "unsafe32" {
            d = d
                .apply_action(&c::ProfileAction::SetSuppression {
                    profile: id,
                    enabled: true,
                })
                .unwrap();
        }
    }
    d
}
fn start(root: &Path, fixtures: &Path, name: &str, kind: &str, mode: output::Mode) -> Case {
    start_settings(
        root,
        fixtures,
        name,
        Settings {
            eq: profile(kind),
            volume_percent: if name == "default24" { 20 } else { 100 },
            ..Default::default()
        },
        mode,
    )
}
fn start_settings(
    root: &Path,
    fixtures: &Path,
    name: &str,
    settings: Settings,
    mode: output::Mode,
) -> Case {
    start_media_settings(root, &fixtures.join(format!("{name}.flac")), settings, mode)
}
fn start_media_settings(root: &Path, media: &Path, settings: Settings, mode: output::Mode) -> Case {
    start_media_settings_capture(root, media, settings, mode, None)
}
fn prepare_media_settings_capture(
    root: &Path,
    media: &Path,
    mut settings: Settings,
    mode: output::Mode,
    capture: Option<(usize, usize)>,
) -> Case {
    fs::create_dir(root).unwrap();
    let exe = root.join("Kouphonic-test.exe");
    fs::write(&exe, b"isolated original Application test root").unwrap();
    let paths = crate::storage::AppPaths::from_executable(&exe).unwrap();
    paths.ensure_directories().unwrap();
    let source = fs::read(media).unwrap();
    let folder = root.join("generated-input");
    fs::create_dir(&folder).unwrap();
    let path = folder.join(format!(
        "original-generated.{}",
        media.extension().unwrap().to_str().unwrap()
    ));
    fs::write(&path, &source).unwrap();
    if mode == output::Mode::ForceF64 {
        settings.audio.config.force_f64 = true;
    }
    {
        let g = crate::ownership::InstallationGuard::acquire(&paths).unwrap();
        settings::save_settings_owned(&paths, &settings, &g).unwrap();
        fs::copy(
            root.join("data/settings.json"),
            root.join("settings-before.json"),
        )
        .unwrap();
    }
    let trace = Arc::new(output::Trace::new(mode));
    if media
        .file_stem()
        .unwrap()
        .to_str()
        .unwrap()
        .starts_with("src-")
        || media
            .file_stem()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("f32-")
    {
        // Gate B semantic clock consumes480 frames per service: nominal10ms,
        // rather than Gate A's accelerated1ms. This is not a timing witness.
        trace.service_wait_ms.store(10, Ordering::Release);
    }
    if let Some((samples, wait_ms)) = capture {
        // Diagnostic-only complete16-second recorder ceiling. Product queue,
        // processing/render buffers and all admission ceilings are unchanged.
        assert!(samples > 0 && samples <= 2_000_000 && wait_ms > 0);
        trace.capture_samples.store(samples, Ordering::Release);
        trace.service_wait_ms.store(wait_ms, Ordering::Release);
    }
    let factory_trace = trace.clone();
    let factory: crate::application::PlaybackFactory = Box::new(move |engine, request| {
        let trace = factory_trace.clone();
        DevicePlayback::with_output_factory(
            engine,
            request.endpoint,
            Box::new(move |_, generation| {
                Ok((
                    crate::platform::output_events::Factory::wrap(output::Factory {
                        trace: trace.clone(),
                        generation,
                    }),
                    output::signals(),
                ))
            }),
        )
    });
    let app = Application::spawn_inner(Some(paths), Some(factory)).unwrap();
    let f = Case {
        app: Some(app),
        root: root.to_owned(),
        trace,
        source,
        path,
    };
    f.view(|v| v.state == ApplicationState::Ready);
    assert_eq!(f.view(|_| true).eq.saved.as_ref(), &settings.eq);
    f
}
fn start_media_settings_capture(
    root: &Path,
    media: &Path,
    settings: Settings,
    mode: output::Mode,
    capture: Option<(usize, usize)>,
) -> Case {
    let f = prepare_media_settings_capture(root, media, settings, mode, capture);
    f.command(|| Command::Import(f.path.clone()));
    let imported = f.view(|v| {
        v.import.finished()
            && v.import.completion_fence
            && v.import.retired
            && v.count == 1
            && v.page.is_some()
    });
    assert_eq!(imported.import.committed, 1, "{imported:?}");
    let id = imported.page.as_ref().unwrap().rows()[0].id();
    f.command(|| Command::Select {
        track: id,
        query_generation: imported.query_generation,
    });
    f.view(|v| v.selected == Some(id));
    f.command(|| Command::Play);
    f
}

#[path = "eq_f32_startup_20261024.rs"]
pub(crate) mod f32_startup;
#[path = "eq_f64_startup_20261024.rs"]
pub(crate) mod f64_startup;
#[path = "eq_gate_b_20261024.rs"]
pub(crate) mod gate_b;
#[path = "eq_integer_startup_20261024.rs"]
pub(crate) mod integer_startup;
fn completed(f: &Case, success: bool) -> ApplicationSnapshot {
    f.view(|v| {
        v.playback.as_ref().is_some_and(|p| {
            p.worker_completed
                && if success {
                    p.state == DeviceState::Ended
                } else {
                    p.failure.is_some()
                }
        })
    })
}
fn compare(
    f: &Case,
    fixtures: &Path,
    name: &str,
    dense: bool,
    identity: pcm::Identity,
) -> serde_json::Value {
    let expected = fs::read(fixtures.join(format!("{name}.f32"))).unwrap();
    let n = expected.len() / 4;
    let sessions = f.trace.sessions.lock().unwrap();
    let s = sessions.last().unwrap().lock().unwrap();
    assert!(s.samples.len() >= n);
    fs::write(
        f.root.join("captured-output.f32"),
        s.samples
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect::<Vec<_>>(),
    )
    .unwrap();
    let mut max_abs = 0f64;
    let mut square = 0f64;
    let mut max_ulp = 0u32;
    for (a, b) in s.samples[..n].iter().copied().zip(
        expected
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes(b.try_into().unwrap())),
    ) {
        assert!(a.is_finite());
        let error = (a as f64 - b as f64).abs();
        max_abs = max_abs.max(error);
        square += error * error;
        let order = |x: f32| {
            let z = x.to_bits();
            if z >> 31 == 0 { z | 0x80000000 } else { !z }
        };
        max_ulp = max_ulp.max(order(a).abs_diff(order(b)));
    }
    let rms = (square / n as f64).sqrt();
    if dense {
        assert!(
            max_abs <= 0.00002 && rms <= 0.000002,
            "dense oracle max={max_abs} rms={rms}"
        );
    } else {
        assert!(
            max_ulp <= 2,
            "{name} scalar oracle ULP={max_ulp} max={max_abs}"
        );
    }
    let (limits, native_bytes) = s.resources.unwrap();
    assert_eq!(limits.slot_frames, 1200);
    assert_eq!(limits.buffer_frames, 2400);
    assert_eq!(limits.prepared_bytes, 1200 * 2 * 8 * 17);
    assert_eq!(limits.prepared_frame_capacity, 1200 * 17);
    assert_eq!(native_bytes, 2400 * 8);
    let requested = s.decision.requested;
    let plan = crate::processing::Plan::new(crate::processing::ConversionConfig {
        source: s.input_spec,
        identity,
        output_rate: s.decision.wire.tuple().rate(),
        output_layout: s.decision.wire.tuple().layout(),
        encoding: s.decision.wire.tuple().encoding(),
        precision: requested.precision,
        explicit_f64_stage: requested.explicit_f64_stage,
        include_lfe: requested.include_lfe,
        lossless_integer_decoder: true,
        ordinary_eq: false,
        phase: crate::processing::FramePhase::ZERO,
        slot_frames: limits.slot_frames,
        native_period_frames: limits.buffer_frames,
    })
    .unwrap();
    assert_eq!(plan.representation(), pcm::Representation::F32);
    let conversion = plan.resources();
    assert_eq!(conversion.src.taps, 0);
    assert_eq!(conversion.filter_state_bytes, 0);
    let worker_scratch = pcm::PoolPlan::for_policy(
        s.decision.wire.tuple().layout(),
        48000,
        [plan.representation(); 8],
        limits
            .slot_frames
            .min(crate::decoder_provider::MAX_CHUNK_FRAMES),
        requested.precision,
    )
    .unwrap();
    let conversion_budget = serde_json::json!({"kind":"source-equivalent constructor budget, reconstructed off render from observed actual spec/decision/limits and Applied identity; not a second Pipeline or allocator measurement","processing_scratch_bytes":conversion.processing_scratch_bytes,"identity_SRC_scratch_included_bytes":conversion.src.scratch_bytes,"SRC_taps":conversion.src.taps,"SRC_filter_state_bytes":conversion.filter_state_bytes,"conversion_pool_reservation_bytes":conversion.prepared_pool_bytes,"worker_scratch_pool_bytes":worker_scratch.charged_bytes(),"worker_scratch_frames":limits.slot_frames.min(crate::decoder_provider::MAX_CHUNK_FRAMES),"provider_chunk_cap_frames":crate::decoder_provider::MAX_CHUNK_FRAMES,"conversion_native_staging_reservation_bytes":conversion.staging.native_bytes,"conversion_prepared_staging_reservation_bytes":conversion.staging.prepared_bytes});
    assert!(s.render_calls > 0);
    assert_eq!(s.render_allocations, 0);
    assert_eq!(s.render_requested_bytes, 0);
    serde_json::json!({"compared_samples":n,"max_absolute_error":max_abs,"rms_error":rms,"max_ulp":max_ulp,"render_calls":s.render_calls,"render_allocations":s.render_allocations,"render_requested_bytes":s.render_requested_bytes,"actual_slot_frames":limits.slot_frames,"actual_pool_charge_bytes":limits.prepared_bytes,"actual_pool_frame_capacity":limits.prepared_frame_capacity,"actual_native_staging_bytes":native_bytes,"conversion_budget":conversion_budget,"first_write_order":s.first_write,"start_order":s.first_start,"refill_order":s.first_refill,"submitted":s.submitted,"consumed":s.consumed,"native_client":false})
}
pub(crate) fn run() {
    let args: Vec<_> = std::env::args().collect();
    let get = |key: &str| PathBuf::from(&args[args.iter().position(|a| a == key).expect(key) + 1]);
    let fixtures = fs::canonicalize(get("--gate-a-fixtures")).unwrap();
    let output = get("--gate-a-output");
    let exe = std::env::current_exe().unwrap();
    let root = exe.parent().unwrap();
    let fixture_base = fs::canonicalize(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("dev/target/playback-gate-a-20261024-r1"),
    )
    .unwrap();
    assert!(fixtures.starts_with(fixture_base));
    assert!(output.starts_with(root.join("data")) && !output.exists());
    fs::create_dir_all(output.parent().unwrap()).unwrap();
    let runtime = crate::playback::runtime::get();
    assert!(runtime.available(), "{}", runtime.unavailable_reason());
    assert_eq!(
        runtime.set_id(),
        "p4-abi2-r3-g1-flac-production-f3-20261018-ordinary-debug"
    );
    let cases = root.join("cases");
    fs::create_dir(&cases).unwrap();
    let mut records = Vec::new();
    for name in [
        "default24",
        "default16",
        "track24",
        "album16",
        "unavailable24",
        "preamp16",
        "applied24",
        "suppression24",
        "dense32",
    ] {
        println!("GATE_A start {name}");
        let f = start(
            &cases.join(name),
            &fixtures,
            name,
            name,
            output::Mode::Normal,
        );
        let v = completed(&f, true);
        let playback = v.playback.as_ref().unwrap();
        assert!(playback.failure.is_none(), "{v:?}");
        assert_eq!(playback.submitted_content_frames, 10000);
        assert_eq!(playback.starvation_frames, 0);
        let applied = v.eq.applied.as_ref().unwrap();
        assert!(applied.accepted_span.matches(&applied.key));
        assert_eq!(applied.key.precision, pcm::Precision::F32);
        assert_eq!(
            applied.key.source.stream.backend,
            crate::metadata::technical::Backend::OptionalFfmpeg
        );
        assert_eq!(
            applied.key.source.stream.codec,
            crate::metadata::technical::Codec::Flac
        );
        let gain = v.eq.gains.applied().unwrap().facts();
        let numerical = gain.numerical();
        let expected_db = match name {
            "track24" | "preamp16" | "dense32" => -6.,
            "album16" => -12.,
            "applied24" => -4.,
            _ => 0.,
        };
        assert_eq!(numerical.effective_db, expected_db);
        match name {
            "track24" | "applied24" | "suppression24" => assert_eq!(
                gain.selection().selected.unwrap().scope,
                c::GainScope::Track
            ),
            "album16" => assert_eq!(
                gain.selection().selected.unwrap().scope,
                c::GainScope::Album
            ),
            _ => assert!(gain.selection().selected.is_none()),
        }
        if name == "dense32" {
            let views = v.eq.coefficients.applied().unwrap().geometry().views();
            assert_eq!(views.len(), 32);
            assert!(views.iter().all(|v| v.activity == p::BandActivity::Active));
        }
        let comparison = compare(&f, &fixtures, name, name == "dense32", applied.key.identity);
        records.push(serde_json::json!({"case":name,"provisional":true,"actual_native":format!("{:?}",applied.key.source.stream.native),"precision":"F32","source_rate":applied.key.source.stream.sample_rate,"key":format!("{:?}",applied.key.identity),"accepted_span":format!("{:?}",applied.accepted_span),"gain":format!("{:?}",gain.selection()),"numerical":format!("{numerical:?}"),"source_status":format!("{:?}",v.eq.gains.applied().unwrap().key().metadata_revision),"comparison":comparison}));
        f.finish(false);
        fs::write(
            output.with_extension("partial.json"),
            serde_json::to_vec_pretty(&records).unwrap(),
        )
        .unwrap();
        println!("GATE_A pass {name}");
    }
    for (name, mode) in [
        ("rate44100", output::Mode::Normal),
        ("rate96000", output::Mode::Normal),
        ("integer32", output::Mode::Normal),
        ("mono16", output::Mode::Normal),
        ("default24", output::Mode::ForceF64),
        ("default24", output::Mode::Endpoint),
        ("default24", output::Mode::Period),
        ("default24", output::Mode::Buffer),
        ("default24", output::Mode::Encoding),
    ] {
        let label = format!("refusal-{name}-{mode:?}");
        println!("GATE_A start {label}");
        let f = start(&cases.join(&label), &fixtures, name, name, mode);
        let v = completed(&f, false);
        {
            let sessions = f.trace.sessions.lock().unwrap();
            let st = sessions[0].lock().unwrap();
            assert_eq!(st.submitted, 0);
            assert_eq!(st.starts, 0);
        }
        assert!(v.eq.applied.is_none());
        assert!(matches!(
            v.playback.as_ref().unwrap().failure,
            Some(DeviceFailure::InitialDspRejected(_))
        ));
        records.push(serde_json::json!({"case":label,"zero_submission":true,"zero_start":true,"failure":format!("{:?}",v.playback.as_ref().unwrap().failure)}));
        f.finish(false);
    }
    for close in [false, true] {
        let label = if close {
            "pending-close"
        } else {
            "pending-stop"
        };
        let f = start(
            &cases.join(label),
            &fixtures,
            "track24",
            "track24",
            output::Mode::BarrierHold,
        );
        wait("actual pending initial barrier", || {
            f.trace.barrier_seen.load(Ordering::Acquire).then_some(())
        });
        assert!(f.view(|_| true).eq.applied.is_none());
        if close {
            f.app.as_ref().unwrap().request_close();
        } else {
            f.command(|| Command::Stop);
            f.view(|v| {
                v.playback.as_ref().is_some_and(|p| {
                    p.state == DeviceState::Stopped
                        && p.worker_completed
                        && p.output_stop_acknowledged
                })
            });
        }
        {
            let sessions = f.trace.sessions.lock().unwrap();
            let st = sessions[0].lock().unwrap();
            assert_eq!(st.submitted, 0);
            assert_eq!(st.starts, 0);
        }
        f.finish(false);
        records.push(serde_json::json!({"case":label,"actual_barrier_pending":true,"zero_write_start":true,"original_join":true}));
    }
    let f = start(
        &cases.join("unsafe-bank"),
        &fixtures,
        "dense32",
        "unsafe32",
        output::Mode::Normal,
    );
    let v = completed(&f, false);
    assert!(v.eq.applied.is_none());
    {
        let sessions = f.trace.sessions.lock().unwrap();
        let st = sessions[0].lock().unwrap();
        assert_eq!(st.submitted, 0);
        assert_eq!(st.starts, 0);
    }
    records.push(serde_json::json!({"case":"unsafe-bank","failure":format!("{:?}",v.playback.as_ref().unwrap().failure),"zero_write_start":true}));
    f.finish(false);

    // Failures keep successful-write truth and the original retirement fence.
    for mode in [
        output::Mode::WriteFail,
        output::Mode::StartFail,
        output::Mode::CloseFail,
    ] {
        let label = format!("failure-{mode:?}");
        let f = start(&cases.join(&label), &fixtures, "track24", "track24", mode);
        let v = completed(&f, false);
        if mode == output::Mode::WriteFail {
            assert!(v.eq.applied.is_none());
        } else {
            assert!(
                v.eq.applied
                    .as_ref()
                    .is_some_and(|a| a.accepted_span.matches(&a.key))
            );
        }
        records.push(serde_json::json!({"case":label,"applied":v.eq.applied.is_some(),"teardown_failure":v.playback.as_ref().unwrap().teardown_failure.is_some()}));
        f.finish(mode == output::Mode::CloseFail);
    }
    let f = start(
        &cases.join("live-deferral"),
        &fixtures,
        "track24",
        "track24",
        output::Mode::Hold,
    );
    let first = f.view(|v| {
        v.eq.applied.is_some()
            && v.playback
                .as_ref()
                .is_some_and(|p| p.state == DeviceState::Playing)
    });
    let old = first.eq.applied.unwrap();
    let id = old.key.profile_id;
    for action in [
        c::ProfileAction::SetPreamp {
            profile: id,
            branch: c::PreampBranch::Applied,
            value: c::PreampDb::new(-3.).unwrap(),
        },
        c::ProfileAction::SetEqEnabled {
            profile: id,
            enabled: true,
        },
    ] {
        let rev = f.save(action);
        let v = f.view(|v| v.eq.deferred.is_some_and(|d| d.document == rev));
        assert_eq!(v.eq.applied.as_ref().unwrap().key, old.key);
    }
    f.command(|| Command::Pause);
    f.view(|v| {
        v.playback
            .as_ref()
            .is_some_and(|p| p.state == DeviceState::Paused && p.worker_completed)
    });
    f.command(|| Command::Play);
    let resumed = f.view(|v| {
        v.eq.applied
            .as_ref()
            .is_some_and(|a| a.key.identity.output_epoch != old.key.identity.output_epoch)
    });
    assert_eq!(
        resumed.eq.applied.as_ref().unwrap().key.document_revision,
        old.key.document_revision
    );
    assert!(resumed.eq.deferred.is_some());
    records.push(serde_json::json!({"case":"live-deferral","scalar_and_topology_saved":true,"resume_retained_document":old.key.document_revision.get()}));
    f.finish(false);
    let tuple = policy::Tuple::new(
        48000,
        3,
        pcm::Encoding::Float32,
        policy::HeaderForm::Extensible,
    )
    .unwrap();
    let r =
        render::Facade::requested_resource_accounting(tuple, 2400, pcm::Precision::F32, 2400 * 8)
            .unwrap();
    let pool = pcm::PoolPlan::new(
        pcm::Conventional::Stereo.layout(),
        48000,
        [pcm::Representation::F64; 8],
        1200,
    )
    .unwrap();
    let report = serde_json::json!({"provisional_gate_a":true,"native_audio_or_gui":false,"runtime":runtime.set_id(),"cases":records,"I_requested_accounting":accounting::report(),"R_requested_accounting":r,"state_layout_bytes":p::DspState::STATE_BYTES,"transport_continuous_1200_frame_pool_charge_bytes":pool.charged_bytes()/8*17,"resource_scope":"actual render Rust allocation observations plus unchanged constructor/layout bounds; native codec allocations/process residency/service timing unmeasured; not native qualification","all_original_owners_joined":true});
    fs::write(&output, serde_json::to_vec_pretty(&report).unwrap()).unwrap();
    println!(
        "GATE_A complete {} cases; all original joins retained",
        report["cases"].as_array().unwrap().len()
    );
}

#[path = "codec_runtime_20261024.rs"]
pub(crate) mod codec_runtime;
