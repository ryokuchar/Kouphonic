//! GPL-3.0-only. Ordinary provider integral AAC program/partial-origin proof.
//! Generated CC0 sources/FAAD reference; no endpoint or application window.
use kouphonic::playback::{output_policy as policy, typed_transport as t};
use kouphonic::{decoder_provider as bridge, import_source, pcm, processing};
use std::{
    collections::BTreeSet,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use t::worker::{ChunkConsumer, Provider, ReadFailure, ReadStatus, SourceFence};
const MATRIX: &str = include_str!(
    "../artifacts/playback-generalization-20261102-r1/integration/ordinary-aac-program-cases-r63/CASES.json"
);
struct Authority(Arc<AtomicBool>);
impl bridge::Authority for Authority {
    fn validate(&mut self, _: &t::worker::Segment) -> bridge::Result<()> {
        if self.0.load(Ordering::Acquire) {
            Ok(())
        } else {
            Err(bridge::Error {
                fault: t::SourceFault::SourceChanged,
                diagnostic: bridge::Diagnostic {
                    cause: bridge::Cause::Stale,
                    os_code: None,
                    detail: "Revoked generated ADTS qualification source".into(),
                },
            })
        }
    }
}
fn stamp(generation: u64) -> bridge::Stamp {
    bridge::Stamp {
        source_generation: 11,
        session: 7,
        output_epoch: 5,
        device_generation: 9,
        settings_revision: 13,
        track_segment: 17,
        handoff_ticket: 0,
        decode_generation: generation,
        membership_revision: 19,
        query_revision: 23,
    }
}
fn fence(segment: &t::worker::Segment) -> SourceFence {
    SourceFence {
        identity: segment.identity,
        decode_generation: segment.decode_generation,
    }
}
fn decision(spec: pcm::StreamSpec, force: bool) -> policy::Decision {
    policy::shared_decision(
        policy::EndpointKey {
            id: "generated-no-endpoint".into(),
            generation: 9,
        },
        policy::Source {
            rate: spec.rate,
            layout: spec.layout,
            native: spec.native,
        },
        policy::Preferences {
            precision: if force {
                pcm::PrecisionPolicy::ForceF64
            } else {
                pcm::PrecisionPolicy::Adaptive
            },
            ..Default::default()
        },
        policy::Tuple::new(
            spec.rate,
            spec.layout.mask(),
            if force {
                pcm::Encoding::Float64
            } else {
                pcm::Encoding::Float32
            },
            policy::HeaderForm::Extensible,
        )
        .unwrap()
        .wire(),
    )
    .unwrap()
}
fn control(segment: &t::worker::Segment) -> Arc<t::Control> {
    let (_, _, control) = t::transport(
        &segment.decision,
        t::Fence {
            epoch: segment.identity.output_epoch,
            device: 9,
            session: 7,
            settings: 13,
        },
        128,
        128,
    )
    .unwrap();
    control
}
fn value<T: Copy>(
    samples: &pcm::Samples<'_, T>,
    frame: usize,
    channel: usize,
    channels: usize,
) -> T {
    match samples {
        pcm::Samples::Interleaved(data) => data[frame * channels + channel],
        pcm::Samples::Planar(planes) => planes[channel][frame],
    }
}
fn loaded(root: &Path) -> serde_json::Value {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
    let approval = kouphonic_ffmpeg_host::approved().unwrap();
    let mut rows = Vec::new();
    for node in approval.nodes {
        let wide = node.name.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
        let module = unsafe { GetModuleHandleW(wide.as_ptr()) };
        assert!(!module.is_null());
        let mut buffer = vec![0u16; 32768];
        let count = unsafe { GetModuleFileNameW(module, buffer.as_mut_ptr(), buffer.len() as u32) }
            as usize;
        assert!(count > 0 && count < buffer.len());
        let actual = fs::canonicalize(PathBuf::from(std::ffi::OsString::from_wide(
            &buffer[..count],
        )))
        .unwrap();
        assert_eq!(
            actual,
            fs::canonicalize(root.join("native/ffmpeg").join(&node.name)).unwrap()
        );
        let bytes = fs::read(&actual).unwrap();
        let hash = kouphonic_ffmpeg_host::hash(&bytes).unwrap();
        assert_eq!(bytes.len() as u64, node.bytes);
        assert!(hash.eq_ignore_ascii_case(&node.sha256));
        rows.push(
            serde_json::json!({"name":node.name,"path":actual,"bytes":bytes.len(),"sha256":hash}),
        );
    }
    assert_eq!(rows.len(), 4);
    serde_json::json!(rows)
}
struct Sink {
    oracle: Arc<Vec<f32>>,
    at: u64,
    channels: usize,
    force: bool,
    identity: pcm::Identity,
    prefix: u64,
    media_start: u64,
    total: u64,
    pushes: usize,
    max_error: f64,
}
impl ChunkConsumer for Sink {
    fn push(&mut self, input: processing::Input<'_>) -> t::Result<()> {
        assert_eq!(input.identity, self.identity);
        assert_eq!(input.source_start, self.at);
        assert_eq!(input.spec.native, pcm::NativeSample::F32);
        assert_eq!(input.spec.layout.channels(), self.channels);
        assert!(
            input.frames > 0 && input.frames <= 512 && self.at + input.frames as u64 <= self.total
        );
        for frame in 0..input.frames {
            for channel in 0..self.channels {
                let position = self.at + frame as u64;
                let actual = match &input.samples {
                    processing::SuppliedSamples::F32(data) => {
                        assert!(!self.force);
                        f64::from(value(data, frame, channel, self.channels))
                    }
                    processing::SuppliedSamples::F64(data) => {
                        assert!(self.force);
                        let v = value(data, frame, channel, self.channels);
                        assert_eq!(v, (v as f32) as f64);
                        v
                    }
                    _ => panic!("AAC program scalar detour"),
                };
                if position < self.prefix {
                    assert_eq!(actual.to_bits(), 0, "Exact positive zero silence");
                } else {
                    let index = (self.media_start + position - self.prefix) as usize
                        * self.channels
                        + channel;
                    let expected = f64::from(self.oracle[index]);
                    let error = (actual - expected).abs();
                    self.max_error = self.max_error.max(error);
                    assert!(
                        error <= 4e-5,
                        "AAC program independent FAAD error {error} at presentation frame {position}, media index {index}"
                    );
                }
            }
        }
        self.at += input.frames as u64;
        self.pushes += 1;
        Ok(())
    }
}
fn checked(workspace: &Path, path: &str, bytes: u64, sha: &str) -> Vec<u8> {
    let data = fs::read(workspace.join(path)).unwrap();
    assert_eq!(data.len() as u64, bytes);
    assert!(
        kouphonic_ffmpeg_host::hash(&data)
            .unwrap()
            .eq_ignore_ascii_case(sha)
    );
    data
}
fn leg(
    runtime: Arc<bridge::OptionalRuntime>,
    path: &Path,
    oracle: Arc<Vec<f32>>,
    case: &serde_json::Value,
    force: bool,
    target: u64,
    generation: u64,
    mode: u8,
) -> serde_json::Value {
    let total = case["total"].as_u64().unwrap();
    let prefix = case["prefix"].as_u64().unwrap();
    let channels = case["channels"].as_u64().unwrap() as usize;
    let rate = case["rate"].as_u64().unwrap() as u32;
    let partial = prefix > 1_000_000 && target < prefix.saturating_sub(512);
    let allowed = Arc::new(AtomicBool::new(true));
    let mut provider =
        bridge::DecoderProvider::with_runtime(Authority(allowed.clone()), runtime.clone());
    let inspected = provider
        .inspect(import_source::identify(path).unwrap(), Default::default())
        .unwrap();
    let facts = inspected.optional_technical().unwrap();
    assert_eq!(
        (facts.rate, facts.mask, facts.native),
        (
            rate,
            if channels == 1 { 4 } else { 3 },
            pcm::NativeSample::F32
        )
    );
    assert_eq!(facts.exact_total, Some(total));
    assert!(facts.trim_known);
    assert!(inspected.header_gain_facts().is_none());
    assert!(bridge::optional_native_resource_accounting()["active"].is_null());
    let spec = inspected.spec().unwrap();
    let segment = provider
        .register(inspected, stamp(generation), decision(spec, force))
        .unwrap();
    let cancel = control(&segment);
    let mut source = provider
        .open(&segment, cancel.cancellation(segment.identity.output_epoch))
        .unwrap();
    assert!(
        bridge::optional_native_resource_accounting()["active"].is_null(),
        "Lazy provider open"
    );
    assert!(fs::OpenOptions::new().write(true).open(path).is_err());
    let mut sink = Sink {
        oracle,
        at: if target > total { 0 } else { target },
        channels,
        force,
        identity: segment.identity,
        prefix,
        media_start: case["start"].as_u64().unwrap(),
        total,
        pushes: 0,
        max_error: 0.0,
    };
    let mut verified_end = false;
    let mut diagnostic = None;
    let mut serial = None;
    if target > total {
        assert!(source.seek(fence(&segment), target).is_err());
        assert!(matches!(
            source.consume(fence(&segment), &mut sink),
            Err(ReadFailure::Source(_))
        ));
        assert_eq!(sink.pushes, 0);
        assert!(provider.completion(segment.identity).is_none());
        assert!(bridge::optional_native_resource_accounting()["active"].is_null());
    } else {
        if target != 0 {
            source.seek(fence(&segment), target).unwrap();
        }
        let mut settled = false;
        for _ in 0..10000 {
            match source.consume(fence(&segment), &mut sink) {
                Ok(ReadStatus::Chunk) => {
                    let snapshot = bridge::optional_native_resource_accounting();
                    let actual = snapshot["active"]["serial"].as_u64().unwrap();
                    if let Some(original) = serial {
                        assert_eq!(actual, original);
                    } else {
                        serial = Some(actual);
                    }
                    if mode == 1 || mode == 2 {
                        if mode == 1 {
                            allowed.store(false, Ordering::Release);
                        } else {
                            cancel.request(segment.identity.output_epoch + 1).unwrap();
                        }
                        let before = (sink.at, sink.pushes);
                        assert!(matches!(
                            source.consume(fence(&segment), &mut sink),
                            Err(ReadFailure::Source(_))
                        ));
                        let first = provider.diagnostic(segment.identity).unwrap();
                        assert_eq!(
                            first.cause,
                            if mode == 1 {
                                bridge::Cause::Stale
                            } else {
                                bridge::Cause::Canceled
                            }
                        );
                        assert_eq!((sink.at, sink.pushes), before);
                        assert!(matches!(
                            source.consume(fence(&segment), &mut sink),
                            Err(ReadFailure::Source(_))
                        ));
                        assert_eq!(provider.diagnostic(segment.identity), Some(first.clone()));
                        assert_eq!((sink.at, sink.pushes), before);
                        diagnostic = Some(format!("{first:?}"));
                        settled = true;
                        break;
                    }
                    if mode == 3 && sink.pushes == 1 {
                        let mut second = bridge::DecoderProvider::with_runtime(
                            Authority(Arc::new(AtomicBool::new(true))),
                            runtime.clone(),
                        );
                        let error = second
                            .inspect(import_source::identify(path).unwrap(), Default::default())
                            .err()
                            .unwrap();
                        assert_eq!(error.diagnostic.cause, bridge::Cause::Limit);
                        assert_eq!(
                            bridge::optional_native_resource_accounting()["active"]["serial"],
                            actual
                        );
                    }
                    if partial {
                        assert!(sink.at <= prefix);
                        assert_eq!(sink.pushes, 1);
                        settled = true;
                        break;
                    }
                }
                Ok(ReadStatus::VerifiedEnd { source_end }) => {
                    assert_eq!(source_end, total);
                    assert_eq!(sink.at, total);
                    let end = provider.optional_completion(segment.identity).unwrap();
                    assert_eq!(end.observed_presentation_frames, total);
                    assert!(end.trim_known);
                    verified_end = true;
                    settled = true;
                    break;
                }
                Err(error) => panic!("Ordinary AAC presentation consume {error:?}"),
            }
        }
        assert!(
            settled,
            "Missing exact EOF/fault/bounded huge silence observation"
        );
    }
    assert_eq!(source.decode_generation(), generation);
    source.retire().unwrap();
    drop(source);
    provider.unregister(segment.identity).unwrap();
    assert!(bridge::optional_native_resource_accounting()["active"].is_null());
    drop(fs::OpenOptions::new().write(true).open(path).unwrap());
    serde_json::json!({"case":case["id"],"force_f64":force,"target":target,"mode":mode,"frames":sink.at,
        "consumer_calls":sink.pushes,"verified_end":verified_end,"bounded_huge_silence_only":partial,
        "max_abs_FAAD_error":sink.max_error,"diagnostic":diagnostic,"trim_known":true,
        "original_native_slot_and_file_pin_returned":true,"passed":true})
}
fn run() -> Result<(), String> {
    unsafe { kouphonic::playback::runtime::initialize() };
    let runtime = kouphonic::playback::runtime::get();
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    if args.len() != 2 || args[0] != "--verify-aac-program" {
        return Err("Expected --verify-aac-program <workspace-root>".into());
    }
    let workspace = PathBuf::from(&args[1]);
    let executable = std::env::current_exe().map_err(|e| e.to_string())?;
    let root = executable.parent().ok_or("Executable root")?;
    let data = root.join("data");
    if data.exists() {
        return Err("Fresh executable-relative data required".into());
    }
    fs::create_dir(&data).map_err(|e| e.to_string())?;
    let input = data.join("input");
    fs::create_dir(&input).map_err(|e| e.to_string())?;
    let mut report = serde_json::json!({"passed":false,"suite":"D13_ordinary_provider_integral_AAC","available":runtime.available(),
        "set_id":runtime.set_id(),"policy":runtime.header_gain_policy().map(|p|p.policy_revision.get()),
        "case_matrix_sha256":kouphonic_ffmpeg_host::hash(MATRIX.as_bytes())?,"rows":[],"input_configs":[],"negative":[],
        "source_encodes":6,"native_allocation_total_complete":false,"audio_endpoint_opened":false,
        "scope":"Real ordinary provider/FAAD/zero bits/F32/ForceF64/integral edits/partial origins/seek/EOF/lease/authority/cancel; no Application output"});
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        assert!(runtime.available(), "{}", runtime.unavailable_reason());
        assert_eq!(
            runtime.set_id(),
            "playback-generalization-20261102-successor-r4"
        );
        assert_eq!(runtime.production_mask(), 31);
        assert_eq!(
            runtime.header_gain_policy().unwrap().policy_revision.get(),
            11
        );
        report["loaded_modules"] = loaded(root);
        let matrix: serde_json::Value = serde_json::from_str(MATRIX).unwrap();
        let cases = matrix["cases"].as_array().unwrap();
        assert_eq!(cases.len(), 50);
        let mut generation = 7000;
        let mut partial_origins = BTreeSet::new();
        for case in cases {
            let original = checked(
                &workspace,
                case["path"].as_str().unwrap(),
                case["bytes"].as_u64().unwrap(),
                case["sha256"].as_str().unwrap(),
            );
            let raw = checked(
                &workspace,
                case["reference"].as_str().unwrap(),
                case["reference_bytes"].as_u64().unwrap(),
                case["reference_sha256"].as_str().unwrap(),
            );
            let oracle = Arc::new(
                raw.chunks_exact(4)
                    .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
                    .collect::<Vec<_>>(),
            );
            let path = input.join(format!("{}.m4a", case["id"].as_str().unwrap()));
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .unwrap();
            file.write_all(&original).unwrap();
            file.sync_all().unwrap();
            drop(file);
            let total = case["total"].as_u64().unwrap();
            let prefix = case["prefix"].as_u64().unwrap();
            let mut targets = BTreeSet::from([
                0,
                1,
                prefix.saturating_sub(1),
                prefix,
                prefix + 1,
                total.saturating_sub(1),
                total,
                total + 1,
            ]);
            if prefix > 1_000_000 {
                targets.insert(prefix / 2);
            }
            for force in [false, true] {
                for &target in &targets {
                    generation += 1;
                    report["rows"].as_array_mut().unwrap().push(leg(
                        runtime.clone(),
                        &path,
                        oracle.clone(),
                        case,
                        force,
                        target,
                        generation,
                        0,
                    ));
                }
            }
            if case["kind"] == "new-partial-origin" {
                partial_origins.insert(case["start"].as_u64().unwrap());
            }
            if case["channels"] == 2
                && case["rate"] == 48000
                && case["prefix"] == 1
                && case["start"] == 0
            {
                for mode in [1, 2, 3] {
                    generation += 1;
                    report["rows"].as_array_mut().unwrap().push(leg(
                        runtime.clone(),
                        &path,
                        oracle.clone(),
                        case,
                        true,
                        0,
                        generation,
                        mode,
                    ));
                }
            }
            assert_eq!(fs::read(&path).unwrap(), original);
            report["input_configs"]
                .as_array_mut()
                .unwrap()
                .push(case.clone());
        }
        assert_eq!(partial_origins, BTreeSet::from([1, 1023]));
        let fractional=workspace.join("dev/target/playback-generalization-20261102-r1/decoder-d13-presentation-r21/legal-fractional-prefix.m4a");
        let bytes = fs::read(&fractional).unwrap();
        let path = input.join("legal-fractional-prefix.m4a");
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        file.write_all(&bytes).unwrap();
        file.sync_all().unwrap();
        drop(file);
        let mut provider = bridge::DecoderProvider::with_runtime(
            Authority(Arc::new(AtomicBool::new(true))),
            runtime.clone(),
        );
        let error = provider
            .inspect(import_source::identify(&path).unwrap(), Default::default())
            .err()
            .unwrap();
        assert_eq!(error.diagnostic.cause, bridge::Cause::Unsupported);
        assert!(bridge::optional_native_resource_accounting()["active"].is_null());
        report["negative"].as_array_mut().unwrap().push(serde_json::json!({"case":"legal-fractional-prefix","error":format!("{error:?}"),"native_owner_returned":true}));
    }));
    report["passed"] = serde_json::json!(result.is_ok());
    if let Err(error) = result {
        report["failure"] = serde_json::json!(
            error
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| error.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or("non-string panic".into())
        );
    }
    fs::write(
        data.join("report.json"),
        serde_json::to_vec_pretty(&report).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    if report["passed"] != true {
        return Err(report["failure"].to_string());
    }
    println!(
        "D13 ordinary provider passed {} rows/50 configurations, partial origins1/1023; no endpoint",
        report["rows"].as_array().unwrap().len()
    );
    Ok(())
}
fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
