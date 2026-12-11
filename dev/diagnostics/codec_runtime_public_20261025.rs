//! GPL-3.0-only. Exactly three reviewable public native cases; explicit opt-in.
#[allow(dead_code)]
#[path = "support/gate_a_headless_20261024.rs"]
mod prior;
#[path = "support/gate_b_receipt_20261024.rs"]
mod receipt;
use kouphonic::{
    application::{
        Application, ApplicationSnapshot, ApplicationState, Command, CommandAdmission,
        EqHeaderGainStatus,
    },
    eq_contract as c,
    playback::{device::DeviceState, runtime},
    settings::{self, Settings},
    storage::AppPaths,
};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};
const CASES: [&str; 3] = ["opus-adaptive", "opus-disabled-f64", "adts-src441"];
const APPROVAL: &[u8] = include_bytes!("../../native/optional-ffmpeg/host/src/approved-set.json");
type Result<T> = std::result::Result<T, String>;
fn require(v: bool, s: &str) -> Result<()> {
    if v { Ok(()) } else { Err(s.into()) }
}
fn parse(a: &[String]) -> Result<Option<(PathBuf, String)>> {
    if a == ["--help"] {
        println!(
            "--run-codec-runtime --fixtures <exe-root/fixtures> --case <opus-adaptive|opus-disabled-f64|adts-src441>"
        );
        return Ok(None);
    }
    if a == ["--check-cli"] {
        require(CASES.len() == 3, "Finite case selection")?;
        require(
            parse(&[
                "--run-codec-runtime".into(),
                "--fixtures".into(),
                "x".into(),
                "--case".into(),
                "unknown".into(),
            ])
            .is_err(),
            "Unknown case admitted",
        )?;
        println!("{{\"parser_control\":true,\"audio\":false,\"codec_initialized\":false}}");
        return Ok(None);
    }
    match a {
        [mode, flag, fixtures, case, name]
            if mode == "--run-codec-runtime"
                && flag == "--fixtures"
                && case == "--case"
                && !fixtures.is_empty()
                && CASES.contains(&name.as_str()) =>
        {
            Ok(Some((PathBuf::from(fixtures), name.clone())))
        }
        _ => Err("Exact finite operands required before initialization".into()),
    }
}
fn handshake(root: &Path) -> Result<()> {
    let manifest = kouphonic_ffmpeg_host::approved()?;
    require(
        runtime::get().available()
            && runtime::get().set_id() == "p4-abi2-adts-libopus-20261024-r1-debug",
        "Exact combined runtime unavailable",
    )?;
    for n in [
        "runtime-ready.json",
        "module-provenance-ack.json",
        "runtime-ready.json.publishing",
        "module-provenance-ack.json.publishing",
    ] {
        require(!root.join(n).exists(), "Readiness root reused")?;
    }
    let digest = kouphonic_ffmpeg_host::hash(APPROVAL)?;
    receipt::publish_new(
        &root.join("runtime-ready.json"),
        &json!({"pid":std::process::id(),"approved_runtime_loaded":true,"set_id":runtime::get().set_id(),"compiled_approval":manifest,"manifest_sha256":digest,"before_application_and_native_output":true}),
    )?;
    let began = Instant::now();
    loop {
        require(
            !root.join("cancel.request").exists(),
            "Canceled before native audio",
        )?;
        if let Some(ack) = receipt::read_new(&root.join("module-provenance-ack.json"))? {
            require(
                ack["pid"] == std::process::id() && ack["manifest_sha256"] == digest,
                "Manifest/PID acknowledgment mismatch",
            )?;
            let names = ack["verified_node_names"]
                .as_array()
                .ok_or("Missing exact node identities")?;
            let wanted: std::collections::BTreeSet<_> =
                manifest.nodes.iter().map(|n| n.name.as_str()).collect();
            let actual: std::collections::BTreeSet<_> =
                names.iter().map(|n| n.as_str().unwrap_or("")).collect();
            require(
                names.len() == wanted.len() && actual == wanted,
                "Exact node acknowledgment mismatch",
            )?;
            return Ok(());
        }
        require(
            began.elapsed() < Duration::from_secs(20),
            "Pre-audio acknowledgment timeout; no output started",
        )?;
        thread::sleep(Duration::from_millis(5));
    }
}
fn view(
    app: &Application,
    root: &Path,
    accept: impl Fn(&ApplicationSnapshot) -> bool,
) -> Result<ApplicationSnapshot> {
    let began = Instant::now();
    loop {
        require(
            !root.join("cancel.request").exists(),
            "Supervisor cancellation; normal original cleanup remains owned",
        )?;
        if let Some(v) = app.snapshot() {
            if v.state == ApplicationState::Error
                || v.playback
                    .as_ref()
                    .is_some_and(|p| p.failure.is_some() || p.teardown_failure.is_some())
            {
                prior::capture_first(&root.join("first-failure-snapshot.json"), &prior::state(&v))?;
                return Err("Actual Application/output fault".into());
            }
            if accept(&v) {
                return Ok(v);
            }
        }
        require(
            began.elapsed() < Duration::from_secs(30),
            "Finite snapshot observer timeout; original cleanup required",
        )?;
        thread::sleep(Duration::from_millis(5));
    }
}
fn command(app: &Application, root: &Path, make: impl Fn() -> Command) -> Result<()> {
    let start = Instant::now();
    loop {
        match app.try_command(make()) {
            Ok(()) => return Ok(()),
            Err(CommandAdmission::Busy | CommandAdmission::Full) => (),
            Err(e) => return Err(format!("{e:?}")),
        };
        require(
            start.elapsed() < Duration::from_secs(20) && !root.join("cancel.request").exists(),
            "Command admission timeout/cancel",
        )?;
        thread::sleep(Duration::from_millis(5));
    }
}
fn run() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let Some((fixtures, name)) = parse(&args)? else {
        return Ok(());
    };
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let root = exe.parent().unwrap();
    require(
        !root.join("data").exists() && !root.join("cases").exists(),
        "Fresh output root required",
    )?;
    let fixtures = fs::canonicalize(fixtures).map_err(|e| e.to_string())?;
    require(
        fixtures == fs::canonicalize(root.join("fixtures")).map_err(|e| e.to_string())?,
        "Only executable-local fixtures",
    )?;
    let manifest: Value = serde_json::from_slice(
        &fs::read(fixtures.join("manifest.json")).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    require(
        manifest["schema"] == "codec-runtime-native-20261025-r1",
        "Reviewed fixture schema required",
    )?;
    let rows = manifest["cases"].as_array().ok_or("No fixtures")?;
    require(rows.len() == 3, "Exactly three declared cases")?;
    let row = rows
        .iter()
        .find(|r| r["name"] == name)
        .ok_or("Missing selected case")?;
    let source_frames = row["source_frames"].as_u64().ok_or("Source count")?;
    let rate = row["source_rate"].as_u64().ok_or("Source rate")?;
    require(
        source_frames >= rate * 16
            && matches!(
                (name.as_str(), rate),
                ("opus-adaptive", 48000) | ("opus-disabled-f64", 48000) | ("adts-src441", 44100)
            ),
        "Genuinely long finite source required",
    )?;
    let input = fixtures.join(row["media"].as_str().ok_or("Media name")?);
    let original = fs::read(&input).map_err(|e| e.to_string())?;
    require(
        kouphonic_ffmpeg_host::hash(&original)? == row["media_sha256"],
        "Fixture byte identity",
    )?;
    unsafe { runtime::initialize() };
    handshake(root)?;
    fs::create_dir(root.join("data")).map_err(|e| e.to_string())?;
    fs::create_dir(root.join("cases")).map_err(|e| e.to_string())?;
    let case = root.join("cases").join(&name);
    fs::create_dir(&case).map_err(|e| e.to_string())?;
    fs::write(
        case.join("headless-case.exe"),
        b"Isolated generated verification installation",
    )
    .map_err(|e| e.to_string())?;
    let paths =
        AppPaths::from_executable(&case.join("headless-case.exe")).map_err(|e| e.to_string())?;
    paths.ensure_directories().map_err(|e| e.to_string())?;
    let media = case.join(input.file_name().unwrap());
    fs::write(&media, &original).map_err(|e| e.to_string())?;
    let mut settings = Settings {
        eq: prior::profile("dense32"),
        volume_percent: 20,
        ..Default::default()
    };
    settings.audio.config.force_f64 = name == "opus-disabled-f64";
    let profile = settings.eq.active_profile_id;
    settings.eq = settings
        .eq
        .apply_action(&c::ProfileAction::SetSuppression {
            profile,
            enabled: true,
        })
        .unwrap();
    if name == "opus-disabled-f64" {
        settings.eq = settings
            .eq
            .apply_action(&c::ProfileAction::SetReplayGainMode {
                profile,
                mode: c::ReplayGainMode::Disabled,
            })
            .unwrap();
    }
    {
        let guard =
            kouphonic::ownership::InstallationGuard::acquire(&paths).map_err(|e| e.to_string())?;
        settings::save_settings_owned(&paths, &settings, &guard).map_err(|e| e.to_string())?;
    }
    let app = Application::start_at(paths.clone()).map_err(|e| e.to_string())?;
    let result = (|| -> Result<Value> {
        view(&app, root, |v| v.state == ApplicationState::Ready)?;
        command(&app, root, || Command::Import(media.clone()))?;
        let imported = view(&app, root, |v| {
            v.count == 1
                && v.import.finished()
                && v.import.retired
                && v.import.completion_fence
                && v.page.is_some()
        })?;
        let track = imported.page.as_ref().unwrap().rows()[0].id();
        command(&app, root, || Command::Select {
            track,
            query_generation: imported.query_generation,
        })?;
        view(&app, root, |v| v.selected == Some(track))?;
        command(&app, root, || Command::Play)?;
        let first = view(&app, root, |v| {
            v.eq.applied.is_some()
                && v.playback.as_ref().is_some_and(|p| {
                    p.state == DeviceState::Playing && p.played_position_frames > 0
                })
        })?;
        let tuple = prior::tuple(&first)?;
        let applied = first.eq.applied.clone().unwrap();
        let gain = first
            .eq
            .gains
            .applied()
            .ok_or("Missing actual gain")?
            .facts();
        require(
            applied.accepted_span.matches(&applied.key)
                && applied.key.precision
                    == if name == "opus-disabled-f64" {
                        kouphonic::pcm::Precision::F64
                    } else {
                        kouphonic::pcm::Precision::F32
                    },
            "Actual key/span/precision",
        )?;
        require(
            applied.key.source.stream.native == kouphonic::metadata::technical::Native::F32
                && u64::from(applied.key.source.stream.sample_rate) == rate,
            "Actual original source facts",
        )?;
        require(
            first.eq.coefficients.applied().is_some_and(|b| {
                b.geometry().views().len() == 32
                    && b.geometry()
                        .views()
                        .iter()
                        .all(|v| v.activity == kouphonic::processing::eq::BandActivity::Active)
            }),
            "32 actual safe sections",
        )?;
        require(
            gain.numerical().effective_db == if name == "opus-adaptive" { -5. } else { -6. },
            "Actual default/Disabled/unavailable numerical gain",
        )?;
        if name.starts_with("opus-") {
            require(
                gain.header() == &EqHeaderGainStatus::Qualified { q78: 1536 },
                "Once-only Opus header credential",
            )?;
            if name == "opus-adaptive" {
                require(
                    gain.selection().requested_mode == c::ReplayGainMode::TrackFallbackAlbum
                        && gain.selection().selected.is_some_and(|s| {
                            s.scheme == c::GainScheme::R128
                                && s.scope == c::GainScope::Track
                                && s.raw_db == -10.
                                && s.target_correction_db == 5.
                        }),
                    "Factory R128 scope/target",
                )?;
            } else {
                require(
                    gain.selection().requested_mode == c::ReplayGainMode::Disabled
                        && gain.selection().selected.is_none(),
                    "Disabled selected optional gain",
                )?;
            }
        } else {
            require(
                gain.header() == &EqHeaderGainStatus::NotOpus
                    && gain.selection().selected.is_none()
                    && applied.key.source.stream.trim
                        == kouphonic::metadata::technical::Trim::Unavailable,
                "ADTS unavailable trim/loudness",
            )?;
        }
        prior::write(&case.join("first.json"), &prior::state(&first))?;
        let began = Instant::now();
        let mut start = None;
        let mut end = None;
        while began.elapsed() < Duration::from_secs(13) {
            let v = view(&app, root, |_| true)?;
            let p = v.playback.as_ref().ok_or("No playback")?;
            require(
                p.state == DeviceState::Playing
                    && p.starvation_frames == 0
                    && v.eq
                        .applied
                        .as_ref()
                        .is_some_and(|a| a.key == applied.key && a.accepted_span.matches(&a.key)),
                "Stable native key/state/starvation",
            )?;
            prior::tuple(&v)?;
            if began.elapsed() >= Duration::from_secs(2) && start.is_none() {
                start = Some(v.clone());
            }
            if began.elapsed() >= Duration::from_secs(12) {
                end = Some(v);
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        let a = start.ok_or("No steady start")?;
        let z = end.ok_or("No steady end")?;
        let delta = z.playback.as_ref().unwrap().played_position_frames
            - a.playback.as_ref().unwrap().played_position_frames;
        require(
            delta > rate * 10 - rate / 5,
            "Source-rate consumed cursor insufficient for10s window",
        )?;
        command(&app, root, || Command::Stop)?;
        let stopped = view(&app, root, |v| {
            v.playback
                .as_ref()
                .is_some_and(|p| p.worker_completed && p.output_stop_acknowledged)
        })?;
        require(
            fs::read(&input).map_err(|e| e.to_string())? == original,
            "Original source changed",
        )?;
        Ok(
            json!({"case":name,"first":prior::state(&first),"tuple":tuple,"steady_start":prior::state(&a),"steady_end":prior::state(&z),"stopped":prior::state(&stopped),"source_progress":delta,"source_rate":rate,"window_seconds":10,"source_complete_provider_frames":source_frames,"native_eof_observed":false,"stop_after_window":true,"source_unchanged":true}),
        )
    })();
    app.request_close();
    while !app.is_finished() {
        thread::sleep(Duration::from_millis(20));
    }
    let last = app.snapshot();
    let joined = app.join().map_err(|e| format!("Original join: {e:?}"));
    prior::write(
        &case.join("original-cleanup.json"),
        &json!({"original_join":format!("{joined:?}"),"last":last.as_ref().map(prior::state),"result_error":result.as_ref().err()}),
    )?;
    joined?;
    let persisted: Settings = serde_json::from_slice(
        &fs::read(case.join("data/settings.json")).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    require(persisted.eq == settings.eq, "Durable Saved mismatch")?;
    let guard =
        kouphonic::ownership::InstallationGuard::acquire(&paths).map_err(|e| e.to_string())?;
    drop(guard);
    let row = result?;
    prior::write(
        &root.join("data/native-report.json"),
        &json!({"cases":[row],"original_joins":true,"native_qualified":false,"adoption":"pending independent review","native_eof_observed":false}),
    )
}
fn main() {
    if let Err(e) = run() {
        eprintln!("Combined native preparation witness HOLD: {e}");
        std::process::exit(1)
    }
}
