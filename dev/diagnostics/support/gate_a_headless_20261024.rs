//! GPL-3.0-only. Public-API headless witness and strict opt-in. No GUI or setters.
use kouphonic::{
    application::{
        Application, ApplicationSnapshot, ApplicationState, Command, CommandAdmission,
        EqOperationPhase, EqOperationStatus,
    },
    eq_contract as c,
    playback::{
        device::{DeviceState, OutputMode},
        runtime,
    },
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
#[allow(dead_code, reason = "Gate A shares the module without publishing or reading Gate B receipts")]
#[path = "gate_b_receipt_20261024.rs"]
mod receipt;
pub const ENDPOINT: &str = "{0.0.0.00000000}.{358b1b1e-4bd2-417c-b141-a41814a7e357}";
pub const CASES: [&str; 5] = [
    "silent16",
    "default24",
    "unavailable24",
    "track24",
    "dense32",
];
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WitnessCampaign {
    CommonF32,
    CommonInteger,
    ForceF64,
    Identity48,
    SrcGateB,
    #[allow(dead_code, reason = "Only the original-startup diagnostics select this campaign")]
    Src96Diagnostic,
    SrcRemaining,
}
const B_CASES: [&str; 4] = [
    "src96-default",
    "src96-dense32",
    "src441-default",
    "src441-dense32",
];
#[derive(Clone, Copy)]
struct CaseRow<'a> {
    name: &'a str,
    fixture: &'a str,
    rate: u32,
    bits: u8,
    dense: bool,
    silent: bool,
    extension: &'static str,
}
fn row(name: &str, campaign: WitnessCampaign) -> Result<CaseRow<'_>> {
    if campaign == WitnessCampaign::ForceF64 {
        let (fixture, extension, rate, bits) = match name {
            "f64-public-wav32" => ("f64-wave32-48", "wav", 48000, 32),
            "f64-public-mp3-vbr" => ("f64-mp3-vbr441", "mp3", 44100, 0),
            "f64-public-flac24" => ("f64-flac24-96", "flac", 96000, 24),
            _ => return Err("Unknown finite ForceF64 case".into()),
        };
        return Ok(CaseRow {
            name,
            fixture,
            rate,
            bits,
            dense: true,
            silent: false,
            extension,
        });
    }
    if campaign == WitnessCampaign::CommonInteger {
        let (fixture, extension, rate) = match name {
            "integer-public-wav" => ("integer-wave48", "wav", 48000),
            "integer-public-aiff" => ("integer-aiff441", "aif", 44100),
            "integer-public-alac" => ("integer-alac441", "m4a", 44100),
            "integer-public-wavpack" => ("integer-wavpack48", "wv", 48000),
            _ => return Err("Unknown finite common integer case".into()),
        };
        return Ok(CaseRow {
            name,
            fixture,
            rate,
            bits: 24,
            dense: true,
            silent: false,
            extension,
        });
    }
    if campaign == WitnessCampaign::CommonF32 {
        let (fixture, extension, rate) = match name {
            "f32-identity-dense32" | "f32-identity-continuity" => ("common-wave48", "wav", 48000),
            "f32-src441-dense32" => ("common-wave441", "wav", 44100),
            "f32-public-mp3" => ("common-mp3-48", "mp3", 48000),
            "f32-public-vorbis" => ("common-vorbis-441", "ogg", 44100),
            "f32-public-aac" => ("common-aac-48", "mp4", 48000),
            "f32-public-opus" => ("common-opus-48", "opus", 48000),
            "f32-public-wave" => ("common-wave441", "wav", 44100),
            _ => return Err("Unknown finite common F32 case".into()),
        };
        return Ok(CaseRow {
            name,
            fixture,
            rate,
            bits: 0,
            dense: true,
            silent: false,
            extension,
        });
    }
    let b = campaign != WitnessCampaign::Identity48;
    require(
        if b {
            B_CASES.contains(&name)
        } else {
            CASES.contains(&name)
        },
        "Unknown finite witness case",
    )?;
    Ok(CaseRow {
        name,
        fixture: if b {
            if name.starts_with("src96-") {
                "src-96000-24-steady16"
            } else {
                "src-44100-16-steady16"
            }
        } else {
            name
        },
        rate: if b {
            if name.starts_with("src96-") {
                96000
            } else {
                44100
            }
        } else {
            48000
        },
        bits: if name == "silent16" || b && name.starts_with("src441-") {
            16
        } else {
            24
        },
        dense: name.ends_with("dense32"),
        silent: name == "silent16" || b && name.ends_with("default"),
        extension: "flac",
    })
}
fn source_window_threshold(rate: u32) -> u64 {
    u64::from(rate) * 470000 / 48000
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObservationPhase {
    ValidateFinal,
    BeforeFailure,
    AfterOriginalJoin,
}
pub type Result<T> = std::result::Result<T, String>;
#[allow(dead_code, reason = "Only staged diagnostic launchers use the module handshake")]
pub fn module_handshake() -> Result<()> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let root = exe.parent().ok_or("No executable root")?;
    if [
        "runtime-ready.json",
        "module-provenance-ack.json",
        "runtime-ready.json.publishing",
        "module-provenance-ack.json.publishing",
    ]
    .iter()
    .any(|name| root.join(name).exists())
    {
        return Err("Diagnostic module handshake root reused".into());
    }
    receipt::publish_new(
        &root.join("runtime-ready.json"),
        &serde_json::json!({"pid":std::process::id(),"approved_runtime_loaded":runtime::get().available(),"set_id":runtime::get().set_id(),"compiled_approval":kouphonic_ffmpeg_host::approved()?,"before_application_and_native_output":true}),
    )?;
    let began = Instant::now();
    loop {
        if root.join("cancel.request").exists() {
            return Err("Canceled during module provenance before audio".into());
        }
        if let Some(ack) = receipt::read_new(&root.join("module-provenance-ack.json"))? {
            if ack["pid"] != std::process::id() || ack["verified_modules"] != 5 {
                return Err("Module provenance acknowledgment identity/count mismatch".into());
            }
            return Ok(());
        }
        if began.elapsed() > std::time::Duration::from_secs(20) {
            return Err(
                "Module provenance acknowledgment unavailable before audio; no output started"
                    .into(),
            );
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Cli {
    Help,
    Check,
    Run(PathBuf),
}
pub fn parse(args: &[String], mode: &str) -> Result<Cli> {
    let fixture_flag = if mode.starts_with("--run-force-f64-") {
        "--force-f64-fixtures"
    } else if mode.starts_with("--run-common-integer-") {
        "--common-integer-fixtures"
    } else if mode.starts_with("--run-common-f32-") {
        "--common-f32-fixtures"
    } else if mode.starts_with("--run-gate-b-") {
        "--gate-b-fixtures"
    } else {
        "--gate-a-fixtures"
    };
    match args {
        [a] if a == "--help" => Ok(Cli::Help),
        [a] if a == "--check-cli" || a == "--check-common-f32-cli" && mode == "--run-common-f32-native" || a == "--check-gate-b-cli" && mode == "--run-gate-b-native" || a=="--check-gate-b-diagnostic-cli" && mode=="--run-gate-b-diagnostic" => Ok(Cli::Check),
        [a, b, p] if a == mode && b == fixture_flag && !p.is_empty() => Ok(Cli::Run(PathBuf::from(p))),
        _ => Err("Expected exactly the reviewed mode and campaign fixture switch <exe-root/fixtures>; no other arguments permitted".into()),
    }
}
pub fn cli(mode: &str) -> Result<Option<PathBuf>> {
    let fixture_flag = if mode.starts_with("--run-force-f64-") {
        "--force-f64-fixtures"
    } else if mode.starts_with("--run-common-integer-") {
        "--common-integer-fixtures"
    } else if mode.starts_with("--run-common-f32-") {
        "--common-f32-fixtures"
    } else if mode.starts_with("--run-gate-b-") {
        "--gate-b-fixtures"
    } else {
        "--gate-a-fixtures"
    };
    let args: Vec<String> = std::env::args().skip(1).collect();
    match parse(&args, mode)? {
        Cli::Run(p) => Ok(Some(p)),
        Cli::Help => {
            println!("{mode} {fixture_flag} <exe-root/fixtures> | --check-cli | --help");
            Ok(None)
        }
        Cli::Check => {
            require(
                selected_cases(WitnessCampaign::ForceF64, false)?
                    == vec![
                        "f64-public-wav32",
                        "f64-public-mp3-vbr",
                        "f64-public-flac24",
                    ]
                    && selected_cases(WitnessCampaign::ForceF64, true).is_err()
                    && row("unbounded", WitnessCampaign::ForceF64).is_err(),
                "Finite ForceF64 cases changed",
            )?;
            require(
                selected_cases(WitnessCampaign::CommonInteger, false)?
                    == vec![
                        "integer-public-wav",
                        "integer-public-aiff",
                        "integer-public-alac",
                        "integer-public-wavpack",
                    ],
                "Integer finite cases changed",
            )?;
            require(
                selected_cases(WitnessCampaign::CommonInteger, true).is_err()
                    && row("unbounded", WitnessCampaign::CommonInteger).is_err(),
                "Integer detailed/unknown case admitted",
            )?;
            require(
                selected_cases(WitnessCampaign::CommonF32, true)?
                    == vec!["f32-identity-continuity", "f32-src441-dense32"],
                "Common detailed cases changed",
            )?;
            require(
                selected_cases(WitnessCampaign::CommonF32, false)?
                    == vec![
                        "f32-public-mp3",
                        "f32-public-vorbis",
                        "f32-public-aac",
                        "f32-public-opus",
                        "f32-public-wave",
                    ],
                "Common public cases changed",
            )?;
            require(
                row("unbounded-codec", WitnessCampaign::CommonF32).is_err(),
                "Unknown common fixture admitted",
            )?;
            require(
                selected_cases(WitnessCampaign::SrcRemaining, true)?
                    == vec!["src96-dense32", "src441-default", "src441-dense32"],
                "Remaining detailed selection changed or repeats completed default",
            )?;
            require(
                selected_cases(WitnessCampaign::SrcGateB, false)?
                    == vec!["src96-dense32", "src441-dense32"],
                "Remaining public selection changed",
            )?;
            require(
                selected_cases(WitnessCampaign::SrcRemaining, false).is_err(),
                "Remaining campaign unexpectedly accepts a public alias",
            )?;
            for (rate, expected) in [(96000, 940000), (44100, 431812), (48000, 470000)] {
                require(
                    source_window_threshold(rate) == expected,
                    "Source/output clock-domain control failed",
                )?;
            }
            for (name, rate, bits, dense, silent) in [
                ("src96-default", 96000, 24, false, true),
                ("src96-dense32", 96000, 24, true, false),
                ("src441-default", 44100, 16, false, true),
                ("src441-dense32", 44100, 16, true, false),
            ] {
                let r = row(name, WitnessCampaign::SrcGateB)?;
                require(
                    (r.rate, r.bits, r.dense, r.silent) == (rate, bits, dense, silent),
                    "Finite SRC case control failed",
                )?;
            }
            require(
                row("unbounded-route", WitnessCampaign::SrcGateB).is_err(),
                "Unknown route accepted",
            )?;
            for bad in [
                vec![],
                vec![mode],
                vec!["--unknown"],
                vec![mode, fixture_flag],
                vec![mode, fixture_flag, "x", "--run-gate-a-semantic"],
                vec![mode, mode, "x"],
                vec![mode, fixture_flag, ""],
            ] {
                if parse(
                    &bad.into_iter().map(str::to_owned).collect::<Vec<_>>(),
                    mode,
                )
                .is_ok()
                {
                    return Err("Malformed CLI accepted".into());
                }
            }
            for (args, expected) in [
                (vec!["--help"], Cli::Help),
                (vec!["--check-cli"], Cli::Check),
                (vec![mode, fixture_flag, "x"], Cli::Run(PathBuf::from("x"))),
            ] {
                if parse(
                    &args.into_iter().map(str::to_owned).collect::<Vec<_>>(),
                    mode,
                )? != expected
                {
                    return Err("Valid CLI rejected".into());
                }
            }
            println!(
                "{{\"parser_controls\":10,\"selection_controls\":3,\"native_open\":false,\"codec_initialized\":false}}"
            );
            Ok(None)
        }
    }
}
fn require(v: bool, why: &str) -> Result<()> {
    if v { Ok(()) } else { Err(why.into()) }
}
fn poll<T>(root: &Path, label: &str, f: impl FnMut() -> Result<Option<T>>) -> Result<T> {
    let began = Instant::now();
    poll_using(
        label,
        f,
        || {
            root.ancestors()
                .take(3)
                .any(|p| p.join("cancel.request").exists())
        },
        || began.elapsed(),
        || thread::sleep(Duration::from_millis(5)),
    )
}
pub(super) fn poll_using<T>(
    label: &str,
    mut f: impl FnMut() -> Result<Option<T>>,
    mut cancelled: impl FnMut() -> bool,
    mut elapsed: impl FnMut() -> Duration,
    mut idle: impl FnMut(),
) -> Result<T> {
    loop {
        if cancelled() {
            return Err(format!("Cancellation requested during {label}"));
        }
        if let Some(v) = f()? {
            return Ok(v);
        }
        if elapsed() > Duration::from_secs(20) {
            return Err(format!(
                "Observation timeout: {label}; normal cleanup still owned"
            ));
        }
        idle();
    }
}
pub(super) fn save_result_pending<T>(
    v: std::result::Result<Option<T>, CommandAdmission>,
) -> Result<Option<T>> {
    match v {
        Ok(v) => Ok(v),
        // The original token stays reserved. Mailbox contention is not a Save rejection.
        Err(CommandAdmission::Busy) => Ok(None),
        Err(e) => Err(format!("Save result: {e:?}")),
    }
}
pub(super) fn saved_ack(
    v: &EqOperationStatus,
    token: c::OperationToken,
    base: c::DocumentRevision,
) -> Result<()> {
    require(
        v.token == token && v.base_revision == base,
        "Save acknowledgment identity changed",
    )?;
    require(
        matches!(
            v.phase,
            EqOperationPhase::Saved | EqOperationPhase::NoChange
        ) && v.document_revision.is_some(),
        "Save did not acknowledge durable Saved",
    )
}

fn view(
    app: &Application,
    root: &Path,
    p: impl Fn(&ApplicationSnapshot) -> bool,
) -> Result<ApplicationSnapshot> {
    let began = Instant::now();
    let mut last = None;
    let result = poll(root, "Application snapshot", || {
        let Some(v) = app.snapshot() else {
            return Ok(None);
        };
        if v.state == ApplicationState::Error {
            return Err(capture_view_failure(
                root,
                &v,
                &format!("Application error: {:?}", v.error),
                began.elapsed(),
            ));
        }
        if v.playback
            .as_ref()
            .is_some_and(|p| p.failure.is_some() || p.teardown_failure.is_some())
        {
            return Err(capture_view_failure(
                root,
                &v,
                &format!("Playback fault: {:?}", v.playback),
                began.elapsed(),
            ));
        }
        if p(&v) {
            Ok(Some(v))
        } else {
            last = Some(v);
            Ok(None)
        }
    });
    if let Err(primary) = &result {
        if !root.join("first-failure-snapshot.json").exists() {
            if let Some(last) = last.as_ref() {
                if let Err(capture_error) = capture_first(
                    &root.join("first-failure-snapshot.json"),
                    &json!({"phase":"view_poll_error","view_elapsed_ns":began.elapsed().as_nanos(),"last_observed_not_new_snapshot":state(last),"offending_snapshot_unavailable":true,"primary":primary}),
                ) {
                    return Err(format!(
                        "{primary}; last-observed-snapshot capture error={capture_error}"
                    ));
                }
            }
        }
    }
    result
}
fn command(app: &Application, root: &Path, command: impl Fn() -> Command) -> Result<()> {
    poll(root, "command", || match app.try_command(command()) {
        Ok(()) => Ok(Some(())),
        Err(CommandAdmission::Busy | CommandAdmission::Full) => Ok(None),
        Err(e) => Err(format!("Command: {e:?}")),
    })
}
fn save(app: &Application, root: &Path, a: c::ProfileAction) -> Result<()> {
    let revision = view(app, root, |_| true)?.eq.saved.revision;
    let token = poll(root, "save admission", || {
        match app.try_eq_action(a.clone(), revision) {
            Ok(t) => Ok(Some(t)),
            Err(CommandAdmission::Busy | CommandAdmission::Full) => Ok(None),
            Err(e) => Err(format!("Save: {e:?}")),
        }
    })?;
    let v = poll(root, "save result", || {
        save_result_pending(app.try_take_eq_result(token))
    })?;
    saved_ack(&v, token, revision)?;
    view(app, root, |s| {
        Some(s.eq.saved.revision) == v.document_revision
    })?;
    Ok(())
}
pub fn profile(name: &str) -> c::EqDocument {
    let mut d = c::EqDocument::default();
    let id = d.active_profile_id;
    if name == "dense32" {
        d = d
            .apply_action(&c::ProfileAction::SetPreamp {
                profile: id,
                branch: c::PreampBranch::WithoutGain,
                value: c::PreampDb::new(-6.).unwrap(),
            })
            .unwrap();
        for _ in 0..32 {
            d = d
                .apply_action(&c::ProfileAction::AddPoint { profile: id })
                .unwrap()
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
                (c::PointField::Gain, -0.25),
                (c::PointField::Q, 0.707),
            ] {
                d = d
                    .apply_action(&c::ProfileAction::SetPoint {
                        profile: id,
                        point,
                        field,
                        value,
                    })
                    .unwrap()
            }
        }
        d = d
            .apply_action(&c::ProfileAction::SetEqEnabled {
                profile: id,
                enabled: true,
            })
            .unwrap();
    }
    d
}
pub fn tuple(v: &ApplicationSnapshot) -> Result<Value> {
    let p = v.playback.as_ref().ok_or("No playback")?;
    let o = p.output.as_ref().ok_or("No actual output")?;
    require(
        o.endpoint_id == ENDPOINT
            && o.actual_mode == OutputMode::Shared
            && o.format.sample_rate == 48000
            && o.format.channels == 2
            && o.format.channel_mask == 3
            && o.format.encoding == kouphonic::playback::conversion::SampleEncoding::Float
            && o.format.container_bits == 32
            && o.format.valid_bits == 32
            && o.buffer_frames == 2400
            && o.period_frames == 480,
        "Actual endpoint/mode/tuple/geometry mismatch",
    )?;
    Ok(
        json!({"endpoint":o.endpoint_id,"mode":format!("{:?}",o.actual_mode),"format":format!("{:?}",o.format),"period":o.period_frames,"buffer":o.buffer_frames}),
    )
}
pub fn state(v: &ApplicationSnapshot) -> Value {
    json!({"application_state":format!("{:?}",v.state),"application_error":format!("{:?}",v.error),"shutdown_error":format!("{:?}",v.shutdown_error),"typed_counters":v.playback.as_ref().map(|p|json!({"state":format!("{:?}",p.state),"generation":p.generation,"source_session":p.source_session,"device_generation":p.device_generation,"source_rate":p.source_sample_rate,"source_total":p.duration_frames,"position_source_frames":p.position_frames,"played_source_frames":p.played_position_frames,"requested_source_frames":p.requested_position_frames,"clock_available":p.clock_available,"submitted_content_output_frames":p.submitted_content_frames,"silence_output_frames":p.silent_frames,"starvation_output_frames":p.starvation_frames,"padding_output_frames":p.padding_frames,"worker_completed":p.worker_completed,"output_stop_acknowledged":p.output_stop_acknowledged,"primary_failure":format!("{:?}",p.failure),"teardown_failure":format!("{:?}",p.teardown_failure)})),"playback":format!("{:?}",v.playback),"applied":format!("{:?}",v.eq.applied),"dsp":format!("{:?}",v.eq.dsp),"saved_revision":format!("{:?}",v.eq.saved.revision),"gain":format!("{:?}",v.eq.gains.applied().map(|g|g.facts())),"deferred":format!("{:?}",v.eq.deferred)})
}
pub fn capture_first(p: &Path, value: &Value) -> Result<()> {
    use std::io::Write;
    let data = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(p)
        .map_err(|e| e.to_string())?;
    file.write_all(&data).map_err(|e| e.to_string())
}
fn capture_view_failure(
    root: &Path,
    v: &ApplicationSnapshot,
    primary: &str,
    elapsed: Duration,
) -> String {
    let captured = capture_first(
        &root.join("first-failure-snapshot.json"),
        &json!({"phase":"view_error","view_elapsed_ns":elapsed.as_nanos(),"same_offending_snapshot":state(v),"primary":primary}),
    );
    format!("{primary}; snapshot_capture={captured:?}")
}
pub fn write(p: &Path, v: &Value) -> Result<()> {
    fs::write(p, serde_json::to_vec_pretty(v).unwrap()).map_err(|e| e.to_string())
}
#[allow(dead_code, reason = "Only the Gate A launcher selects the identity campaign")]
pub fn run(
    fixtures: PathBuf,
    detailed: bool,
    factory: impl FnMut(AppPaths) -> std::io::Result<Application>,
    observation: impl FnMut(Option<&ApplicationSnapshot>, ObservationPhase) -> Result<Value>,
) -> Result<()> {
    run_for(
        WitnessCampaign::Identity48,
        fixtures,
        detailed,
        factory,
        observation,
    )
}
#[allow(dead_code, reason = "Only the Gate B launcher selects the SRC campaign")]
pub fn run_gate_b(
    fixtures: PathBuf,
    detailed: bool,
    factory: impl FnMut(AppPaths) -> std::io::Result<Application>,
    observation: impl FnMut(Option<&ApplicationSnapshot>, ObservationPhase) -> Result<Value>,
) -> Result<()> {
    run_for(
        WitnessCampaign::SrcGateB,
        fixtures,
        detailed,
        factory,
        observation,
    )
}
pub fn selected_cases(campaign: WitnessCampaign, detailed: bool) -> Result<Vec<&'static str>> {
    Ok(match (campaign, detailed) {
        (WitnessCampaign::ForceF64, false) => vec![
            "f64-public-wav32",
            "f64-public-mp3-vbr",
            "f64-public-flac24",
        ],
        (WitnessCampaign::ForceF64, true) => {
            return Err("ForceF64 campaign has no detailed graph".into());
        }
        (WitnessCampaign::CommonInteger, false) => vec![
            "integer-public-wav",
            "integer-public-aiff",
            "integer-public-alac",
            "integer-public-wavpack",
        ],
        (WitnessCampaign::CommonInteger, true) => {
            return Err("Integer campaign has no detailed graph".into());
        }
        (WitnessCampaign::CommonF32, true) => vec!["f32-identity-continuity", "f32-src441-dense32"],
        (WitnessCampaign::CommonF32, false) => vec![
            "f32-public-mp3",
            "f32-public-vorbis",
            "f32-public-aac",
            "f32-public-opus",
            "f32-public-wave",
        ],
        (WitnessCampaign::SrcRemaining, true) => {
            vec!["src96-dense32", "src441-default", "src441-dense32"]
        }
        (WitnessCampaign::SrcRemaining, false) => {
            return Err("Remaining campaign has only a detailed graph".into());
        }
        (WitnessCampaign::Src96Diagnostic, true) => vec!["src96-default"],
        (WitnessCampaign::Src96Diagnostic, false) => {
            return Err("Diagnostic has no public graph".into());
        }
        (WitnessCampaign::Identity48, true) => CASES.to_vec(),
        (WitnessCampaign::Identity48, false) => vec!["silent16", "dense32"],
        (WitnessCampaign::SrcGateB, true) => B_CASES.to_vec(),
        (WitnessCampaign::SrcGateB, false) => vec!["src96-dense32", "src441-dense32"],
    })
}

pub fn run_for(
    campaign: WitnessCampaign,
    fixtures: PathBuf,
    detailed: bool,
    mut factory: impl FnMut(AppPaths) -> std::io::Result<Application>,
    mut observation: impl FnMut(Option<&ApplicationSnapshot>, ObservationPhase) -> Result<Value>,
) -> Result<()> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let root = exe.parent().unwrap();
    require(
        !root.join("data").exists() && !root.join("cases").exists(),
        "Fresh isolated executable root required",
    )?;
    let fixtures = fs::canonicalize(fixtures).map_err(|e| e.to_string())?;
    require(
        fixtures == fs::canonicalize(root.join("fixtures")).map_err(|e| e.to_string())?,
        "Only the isolated exe-root/fixtures tree is permitted",
    )?;
    let manifest: Value = serde_json::from_slice(
        &fs::read(fixtures.join("manifest.json")).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    require(
        match campaign {
            WitnessCampaign::ForceF64 => {
                manifest["schema"] == "force-f64-native-20261024-r1"
                    && !detailed
                    && manifest["cases"].as_array().is_some_and(|rows| {
                        rows.len() == 3
                            && rows
                                .iter()
                                .zip([
                                    ("f64-wave32-48", 48000, 768000),
                                    ("f64-mp3-vbr441", 44100, 705600),
                                    ("f64-flac24-96", 96000, 1536000),
                                ])
                                .all(|(r, (name, rate, frames))| {
                                    r["name"] == name
                                        && r["source_rate"] == rate
                                        && r["source_frames"] == frames
                                        && r["source_seconds"] == 16
                                        && r["retained_48000_frames"] == 768000
                                        && r["precision_policy"] == "ForceF64"
                                })
                    })
            }
            WitnessCampaign::CommonInteger => {
                manifest["schema"] == "common-integer-native-20261024-r1"
                    && !detailed
                    && manifest["cases"].as_array().is_some_and(|rows| {
                        rows.len() == 4
                            && rows.iter().all(|r| {
                                r["valid_bits"] == 24
                                    && r["source_seconds"] == 16
                                    && r["retained_48000_frames"] == 768000
                                    && (r["source_rate"] == 48000 && r["source_frames"] == 768000
                                        || r["source_rate"] == 44100
                                            && r["source_frames"] == 705600)
                            })
                    })
            }
            WitnessCampaign::CommonF32 => {
                manifest["schema"] == "common-f32-native-20261024-r1"
                    && manifest["diagnostic_event_capacity"] == 32768
                    && manifest["cases"].as_array().is_some_and(|rows| {
                        rows.len() == 6
                            && rows.iter().all(|r| {
                                r["native"] == "F32"
                                    && r["source_seconds"] == 16
                                    && r["retained_48000_frames"] == 768000
                                    && (r["source_rate"] == 48000 && r["source_frames"] == 768000
                                        || r["source_rate"] == 44100
                                            && r["source_frames"] == 705600)
                            })
                    })
            }
            WitnessCampaign::Identity48 => {
                manifest["frames_each"] == 768000
                    && manifest["cases"].as_array().is_some_and(|v| v.len() == 5)
            }
            WitnessCampaign::SrcGateB
            | WitnessCampaign::Src96Diagnostic
            | WitnessCampaign::SrcRemaining => manifest["cases"].as_array().is_some_and(|v| {
                v.len() == 2
                    && [(96000, 24, 1536000), (44100, 16, 705600)].into_iter().all(
                        |(rate, bits, frames)| {
                            v.iter()
                                .filter(|r| {
                                    r["source_rate"] == rate
                                        && r["valid_bits"] == bits
                                        && r["source_frames"] == frames
                                        && r["retained_48000_frames"] == 768000
                                        && r["source_seconds"] == 16
                                })
                                .count()
                                == 1
                        },
                    )
            }),
        },
        "Only reviewed long fixtures permitted",
    )?;
    require(
        runtime::get().available()
            && runtime::get().set_id() == "p4-abi2-r3-mp4-skip-20261024-r1-ordinary-debug",
        "Exact approved runtime unavailable",
    )?;
    fs::create_dir(root.join("data")).map_err(|e| e.to_string())?;
    fs::create_dir(root.join("cases")).map_err(|e| e.to_string())?;
    let names = selected_cases(campaign, detailed)?;
    let mut records = Vec::new();
    for name in names {
        let route = row(name, campaign)?;
        let case = root.join("cases").join(name);
        fs::create_dir(&case).map_err(|e| e.to_string())?;
        let exe = case.join("headless-case.exe");
        fs::write(&exe, b"isolated generated verification installation")
            .map_err(|e| e.to_string())?;
        let paths = AppPaths::from_executable(&exe).map_err(|e| e.to_string())?;
        paths.ensure_directories().map_err(|e| e.to_string())?;
        let original = fs::read(fixtures.join(format!("{}.{}", route.fixture, route.extension)))
            .map_err(|e| e.to_string())?;
        let input = case.join(format!("generated.{}", route.extension));
        fs::write(&input, &original).map_err(|e| e.to_string())?;
        let mut settings = Settings {
            eq: profile(if route.dense { "dense32" } else { name }),
            volume_percent: if route.silent { 0 } else { 20 },
            ..Default::default()
        };
        if campaign == WitnessCampaign::ForceF64 {
            settings.audio.config.force_f64 = true;
            let id = settings.eq.active_profile_id;
            settings.eq = settings
                .eq
                .apply_action(&c::ProfileAction::SetSuppression {
                    profile: id,
                    enabled: true,
                })
                .unwrap();
        }
        {
            let g = kouphonic::ownership::InstallationGuard::acquire(&paths)
                .map_err(|e| e.to_string())?;
            settings::save_settings_owned(&paths, &settings, &g).map_err(|e| e.to_string())?;
        }
        let case_began = Instant::now();
        let app = factory(paths.clone()).map_err(|e| e.to_string())?;
        let mut capture_errors = Vec::<String>::new();
        // Every fallible observation is enclosed; all paths request normal close
        // and join the same Application. A timeout never fabricates safe release.
        let result = (|| -> Result<Value> {
            view(&app, &case, |v| v.state == ApplicationState::Ready)?;
            command(&app, &case, || Command::Import(input.clone()))?;
            let imported = view(&app, &case, |v| {
                v.count == 1
                    && v.import.finished()
                    && v.import.retired
                    && v.import.completion_fence
                    && v.page.is_some()
            })?;
            let id = imported.page.as_ref().unwrap().rows()[0].id();
            command(&app, &case, || Command::Select {
                track: id,
                query_generation: imported.query_generation,
            })?;
            view(&app, &case, |v| v.selected == Some(id))?;
            command(&app, &case, || Command::Play)?;
            let first = view(&app, &case, |v| {
                v.playback.as_ref().is_some_and(|p| {
                    p.state == DeviceState::Playing && p.played_position_frames > 0
                }) && v.eq.applied.is_some()
            })?;
            if let Err(e) = capture_first(
                &case.join("first-applied-playing.json"),
                &json!({"case_elapsed_ns":case_began.elapsed().as_nanos(),"snapshot":state(&first)}),
            ) {
                capture_errors.push(format!("first snapshot: {e}"));
            }
            let actual = tuple(&first)?;
            let admitted = first.eq.applied.clone().unwrap();
            require(
                admitted.accepted_span.matches(&admitted.key)
                    && admitted.key.precision
                        == if campaign == WitnessCampaign::ForceF64 {
                            kouphonic::pcm::Precision::F64
                        } else {
                            kouphonic::pcm::Precision::F32
                        },
                "Applied key/span/precision mismatch",
            )?;
            require(
                admitted.key.source.stream.sample_rate == route.rate
                    && admitted.key.source.stream.channel_mask == 3
                    && admitted.key.source.stream.native
                        == if campaign == WitnessCampaign::ForceF64 {
                            if route.bits == 0 {
                                kouphonic::metadata::technical::Native::F32
                            } else {
                                kouphonic::metadata::technical::Native::Integer {
                                    signed: true,
                                    container_bits: 32,
                                    valid_bits: route.bits,
                                }
                            }
                        } else if campaign == WitnessCampaign::CommonInteger {
                            kouphonic::metadata::technical::Native::Integer {
                                signed: true,
                                container_bits: if matches!(
                                    name,
                                    "integer-public-wav" | "integer-public-aiff"
                                ) {
                                    24
                                } else {
                                    32
                                },
                                valid_bits: 24,
                            }
                        } else if campaign == WitnessCampaign::CommonF32 {
                            kouphonic::metadata::technical::Native::F32
                        } else {
                            kouphonic::metadata::technical::Native::Integer {
                                signed: true,
                                container_bits: 32,
                                valid_bits: route.bits,
                            }
                        },
                "Actual source mismatch",
            )?;
            let g = first.eq.gains.applied().ok_or("No Applied gain facts")?;
            require(
                g.facts().numerical().effective_db
                    == if name == "f32-public-opus" {
                        -5.
                    } else if name == "track24" || route.dense {
                        -6.
                    } else {
                        0.
                    },
                "Actual selected gain/preamp mismatch",
            )?;
            require(
                g.facts().selection().selected.is_some()
                    == (name == "track24"
                        || matches!(
                            campaign,
                            WitnessCampaign::CommonF32
                                | WitnessCampaign::CommonInteger
                                | WitnessCampaign::ForceF64
                        )),
                "Actual ReplayGain selection mismatch",
            )?;
            if matches!(
                campaign,
                WitnessCampaign::CommonInteger | WitnessCampaign::ForceF64
            ) {
                require(
                    g.facts()
                        .selection()
                        .selected
                        .is_some_and(|s| s.scheme == c::GainScheme::ClassicReplayGain),
                    "Integer classic gain scheme mismatch",
                )?;
            }
            if campaign == WitnessCampaign::CommonF32 {
                require(
                    g.facts().selection().selected.is_some_and(|s| {
                        s.scheme
                            == if name == "f32-public-opus" {
                                c::GainScheme::R128
                            } else {
                                c::GainScheme::ClassicReplayGain
                            }
                    }),
                    "Common source gain scheme mismatch",
                )?;
                if name == "f32-public-opus" {
                    require(
                        g.facts().header()
                            == &kouphonic::application::EqHeaderGainStatus::Qualified { q78: 1536 },
                        "Actual nonzero Opus header credential mismatch",
                    )?;
                }
            }
            if route.dense {
                require(
                    first.eq.coefficients.applied().is_some_and(|g| {
                        g.geometry().views().len() == 32
                            && g.geometry().views().iter().all(|b| {
                                b.activity == kouphonic::processing::eq::BandActivity::Active
                            })
                    }),
                    "32 active sections not observed",
                )?;
            }
            require(
                g.facts().numerical().src_db == if route.rate != 48000 { 6. } else { 0. },
                "Actual SRC headroom mismatch",
            )?;
            let continuity_only = name == "f32-identity-continuity";
            let began = Instant::now();
            let mut steady_ns = None;
            let mut end_ns = None;
            let mut steady = None;
            let mut end = None;
            while !continuity_only && began.elapsed() < Duration::from_secs(13) {
                let v = view(&app, &case, |_| true)?;
                let observed_at = Instant::now();
                let p = v.playback.as_ref().ok_or("Playback disappeared")?;
                if p.state != DeviceState::Playing || p.starvation_frames != 0 {
                    let primary = format!(
                        "Unexpected state/starvation in fixed service window: state={:?}; starvation={}; state_violation={}; starvation_violation={}",
                        p.state,
                        p.starvation_frames,
                        p.state != DeviceState::Playing,
                        p.starvation_frames != 0
                    );
                    let raw = observation(Some(&v), ObservationPhase::BeforeFailure);
                    let captured = capture_first(
                        &case.join("first-failure-snapshot.json"),
                        &json!({"phase":"fixed_service_predicate","case_elapsed_ns":observed_at.duration_since(case_began).as_nanos(),"service_elapsed_ns":observed_at.duration_since(began).as_nanos(),"state_violation":p.state!=DeviceState::Playing,"starvation_violation":p.starvation_frames!=0,"primary":primary,"same_offending_snapshot":state(&v),"raw_observer":raw.as_ref().ok(),"observer_error":raw.as_ref().err()}),
                    );
                    if let Err(e) = &captured {
                        capture_errors.push(format!("offending snapshot: {e}"));
                    }
                    return Err(format!("{primary}; snapshot_capture={captured:?}"));
                }
                require(
                    v.eq.applied.as_ref().is_some_and(|a| a.key == admitted.key),
                    "Applied changed without admission",
                )?;
                if campaign == WitnessCampaign::ForceF64 {
                    tuple(&v)?;
                    require(
                        v.eq.applied.as_ref().is_some_and(|a| {
                            a.key.precision == kouphonic::pcm::Precision::F64
                                && a.accepted_span.matches(&a.key)
                        }),
                        "Stable F64 Applied/span mismatch",
                    )?;
                }
                if began.elapsed() >= Duration::from_secs(2) && steady.is_none() {
                    steady_ns = Some(began.elapsed().as_nanos());
                    steady = Some(v.clone());
                    write(&case.join("steady-start.json"), &state(&v))?;
                }
                if began.elapsed() >= Duration::from_secs(12) && end.is_none() {
                    end_ns = Some(began.elapsed().as_nanos());
                    end = Some(v.clone());
                    write(&case.join("steady-end.json"), &state(&v))?;
                }
                thread::sleep(Duration::from_millis(20));
            }
            let a = if continuity_only {
                first.clone()
            } else {
                steady.ok_or("No steady start")?
            };
            let b = if continuity_only {
                first.clone()
            } else {
                end.ok_or("No steady end")?
            };
            require(
                continuity_only
                    || b.playback.as_ref().unwrap().played_position_frames
                        > a.playback.as_ref().unwrap().played_position_frames
                            + source_window_threshold(route.rate),
                "Consumed clock did not advance through ten-second window",
            )?;
            if continuity_only {
                let progressed = view(&app, &case, |v| {
                    v.playback.as_ref().is_some_and(|p| {
                        p.played_position_frames
                            > first.playback.as_ref().unwrap().played_position_frames + 480
                    })
                })?;
                require(
                    progressed.playback.as_ref().is_some_and(|p| {
                        p.state == DeviceState::Playing && p.starvation_frames == 0
                    }) && progressed
                        .eq
                        .applied
                        .as_ref()
                        .is_some_and(|a| a.key == admitted.key),
                    "Continuity startup changed Applied/state/starvation",
                )?;
                write(&case.join("continuity-progress.json"), &state(&progressed))?;
            }
            if detailed && route.dense {
                let id = first.eq.saved.active_profile_id;
                save(
                    &app,
                    &case,
                    c::ProfileAction::SetPreamp {
                        profile: id,
                        branch: if campaign == WitnessCampaign::CommonF32 {
                            c::PreampBranch::Applied
                        } else {
                            c::PreampBranch::WithoutGain
                        },
                        value: c::PreampDb::new(-7.).unwrap(),
                    },
                )?;
                let v = view(&app, &case, |v| {
                    v.eq.deferred
                        .as_ref()
                        .is_some_and(|d| d.document == v.eq.saved.revision)
                })?;
                write(&case.join("scalar-saved-deferred.json"), &state(&v))?;
                require(
                    v.eq.applied.as_ref().is_some_and(|a| a.key == admitted.key),
                    "Saved scalar promoted live",
                )?;
                require(
                    v.playback.as_ref().is_some_and(|p| {
                        p.state == DeviceState::Playing && p.starvation_frames == 0
                    }),
                    "Live scalar deferral interrupted admitted audio",
                )?;
                let point = v.eq.saved.active_profile().unwrap().points.as_slice()[0].id;
                save(
                    &app,
                    &case,
                    c::ProfileAction::SetPoint {
                        profile: id,
                        point,
                        field: c::PointField::Frequency,
                        value: 1010.,
                    },
                )?;
                let v = view(&app, &case, |v| {
                    v.eq.deferred
                        .as_ref()
                        .is_some_and(|d| d.document == v.eq.saved.revision)
                })?;
                write(&case.join("topology-saved-deferred.json"), &state(&v))?;
                require(
                    v.eq.applied.as_ref().is_some_and(|a| a.key == admitted.key),
                    "Saved topology promoted live",
                )?;
                require(
                    v.playback.as_ref().is_some_and(|p| {
                        p.state == DeviceState::Playing && p.starvation_frames == 0
                    }),
                    "Live topology deferral interrupted admitted audio",
                )?;
            }
            command(&app, &case, || Command::Stop)?;
            let stopped = view(&app, &case, |v| {
                v.playback
                    .as_ref()
                    .is_some_and(|p| p.worker_completed && p.output_stop_acknowledged)
            })?;
            require(
                fs::read(&input).map_err(|e| e.to_string())? == original,
                "Generated original changed",
            )?;
            Ok(
                json!({"case":route.name,"source_rate":route.rate,"valid_bits":route.bits,"source_fixture":route.fixture,"steady_start_monotonic_ns":steady_ns,"steady_end_monotonic_ns":end_ns,"first":state(&first),"tuple":actual,"steady_start":state(&a),"steady_end":state(&b),"stopped":state(&stopped),"observation":observation(Some(&stopped),ObservationPhase::ValidateFinal)?,"window_seconds":if continuity_only {0} else {10},"continuity_only":continuity_only,"poll_ms":20,"source_unchanged":true,"saved":format!("{:?}",stopped.eq.saved)}),
            )
        })();
        if result.is_err() {
            let raw = observation(None, ObservationPhase::BeforeFailure);
            if let Err(e) = capture_first(
                &case.join("raw-before-cleanup.json"),
                &json!({"phase":"before_original_cleanup","raw":raw.as_ref().ok(),"observer_error":raw.as_ref().err()}),
            ) {
                capture_errors.push(format!("pre-cleanup raw: {e}"));
            }
        }
        let saved = app.snapshot().map(|v| v.eq.saved);
        app.request_close();
        let closing = Instant::now();
        let mut warned = false;
        let mut cleanup_note_error = None;
        while !app.is_finished() {
            if closing.elapsed() > Duration::from_secs(20) && !warned {
                if let Err(error) = write(
                    &case.join("CLEANUP_PENDING.json"),
                    &json!({"original_owner_retained":true,"release_unproven":true}),
                ) {
                    // A receipt failure cannot abandon the original close/join.
                    cleanup_note_error = Some(error);
                }
                warned = true;
            }
            thread::sleep(Duration::from_millis(20));
        }
        let last_snapshot = app.snapshot();
        let joined = app.join().map_err(|e| format!("Original join: {e:?}"));
        let raw = observation(last_snapshot.as_ref(), ObservationPhase::AfterOriginalJoin);
        if let Err(e) = capture_first(
            &case.join("raw-after-original-join.json"),
            &json!({"phase":"after_original_join","last_original_snapshot":last_snapshot.as_ref().map(state),"original_join":format!("{joined:?}"),"raw":raw.as_ref().ok(),"observer_error":raw.as_ref().err()}),
        ) {
            capture_errors.push(format!("post-join raw: {e}"));
        }
        if let Err(e) = raw {
            capture_errors.push(format!("post-join observer: {e}"));
        }
        let persisted: Settings = serde_json::from_slice(
            &fs::read(case.join("data/settings.json")).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        let durable = saved.is_some_and(|s| persisted.eq == *s);
        let lock =
            kouphonic::ownership::InstallationGuard::acquire(&paths).map_err(|e| e.to_string())?;
        drop(lock);
        let outcome = match (result, joined, durable) {
            (Ok(v), Ok(()), true) if cleanup_note_error.is_none() && capture_errors.is_empty() => {
                Ok(v)
            }
            (a, b, c) => Err(format!(
                "Case {name}: result={a:?}; join={b:?}; durable_saved={c}; cleanup_receipt={cleanup_note_error:?}; capture_errors={capture_errors:?}"
            )),
        };
        match outcome {
            Ok(v) => records.push(v),
            Err(e) => {
                write(
                    &root.join("data/FAILURE.json"),
                    &json!({"case":name,"error":e,"completed_cases":records,"original_join":true}),
                )?;
                return Err(e);
            }
        }
        write(
            &root.join("data/native-report.partial.json"),
            &json!(records),
        )?;
    }
    write(
        &root.join("data/native-report.json"),
        &json!({"detailed":detailed,"cases":records,"original_joins":true,"native_qualified":false,"adoption":"pending independent review","cpu_percent":null,"cpu_percentage_reason":"unresolved numerator precision; raw process observer only"}),
    )
}
