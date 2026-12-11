//! GPL-3.0-only. Ordinary provider full-header Opus precision/seek/EOF proof.
//! Generated CC0 sources/reviewed exact direct-API routing reference; no endpoint or application window.
mod expected;
use kouphonic::playback::{output_policy as policy, typed_transport as t};
use kouphonic::{decoder_provider as bridge, import_source, pcm, processing};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use t::worker::{ChunkConsumer, Provider, ReadFailure, ReadStatus, SourceFence};
const MATRIX: &str = include_str!("matrices/OPUS_BOUNDARIES.json");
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
    let approval = expected::manifest();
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
    total: u64,
    pushes: usize,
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
        for f in 0..input.frames {
            for c in 0..self.channels {
                let expected = self.oracle[(self.at as usize + f) * self.channels + c];
                match &input.samples {
                    processing::SuppliedSamples::F32(p) => {
                        assert!(!self.force);
                        assert_eq!(
                            value(p, f, c, self.channels).to_bits(),
                            expected.to_bits(),
                            "Exact native F32 at {} channel{c}",
                            self.at + f as u64
                        );
                    }
                    processing::SuppliedSamples::F64(p) => {
                        assert!(self.force);
                        assert_eq!(
                            value(p, f, c, self.channels).to_bits(),
                            f64::from(expected).to_bits(),
                            "Exact F64 widening at {} channel{c}",
                            self.at + f as u64
                        );
                    }
                    _ => panic!("Opus integer detour"),
                }
            }
        }
        self.at += input.frames as u64;
        self.pushes += 1;
        Ok(())
    }
}
fn checked(workspace: &Path, row: &serde_json::Value) -> Vec<u8> {
    let b = fs::read(workspace.join(row["path"].as_str().unwrap())).unwrap();
    assert_eq!(b.len() as u64, row["bytes"].as_u64().unwrap());
    assert!(
        kouphonic_ffmpeg_host::hash(&b)
            .unwrap()
            .eq_ignore_ascii_case(row["sha256"].as_str().unwrap())
    );
    b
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
    let total = case["frames"].as_u64().unwrap();
    let channels = case["channels"].as_u64().unwrap() as usize;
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
            48000,
            case["mask"].as_u64().unwrap() as u32,
            pcm::NativeSample::F32
        )
    );
    // Ogg duration is not an exact total at inspect. The original serial
    // decoder establishes trim/count only at verified drain/EOF below.
    assert_eq!(facts.exact_total, None);
    assert!(!facts.trim_known);
    let gain = inspected
        .header_gain_facts()
        .expect("Full authenticated header provenance");
    let policy = runtime.header_gain_policy().unwrap();
    assert!(gain.qualifies(
        &gain.source,
        policy,
        case["gain_q78"].as_i64().unwrap() as i16
    ));
    assert_eq!(
        gain.application,
        kouphonic::eq_contract::HeaderApplication::AppliedOnce
    );
    let expected_gain = gain.clone();
    assert!(bridge::optional_native_resource_accounting()["active"].is_null());
    let spec = inspected.spec().unwrap();
    let segment = provider
        .register(inspected, stamp(generation), decision(spec, force))
        .unwrap();
    assert!(
        provider.header_gain_facts(&segment).unwrap().is_none(),
        "Actual initialization is lazy"
    );
    let cancel = control(&segment);
    let mut source = provider
        .open(&segment, cancel.cancellation(segment.identity.output_epoch))
        .unwrap();
    assert!(
        bridge::optional_native_resource_accounting()["active"].is_null(),
        "Lazy open"
    );
    assert!(fs::OpenOptions::new().write(true).open(path).is_err());
    let mut sink = Sink {
        oracle,
        at: if target > total { 0 } else { target },
        channels,
        force,
        identity: segment.identity,
        total,
        pushes: 0,
    };
    let mut ended = false;
    let mut fault = None;
    let mut original = None;
    if target > total {
        assert!(source.seek(fence(&segment), target).is_err());
        assert!(matches!(
            source.consume(fence(&segment), &mut sink),
            Err(ReadFailure::Source(_))
        ));
        assert_eq!(sink.pushes, 0);
        assert!(provider.completion(segment.identity).is_none());
    } else {
        if target != 0 {
            source.seek(fence(&segment), target).unwrap();
        }
        let mut settled = false;
        for _ in 0..10000 {
            match source.consume(fence(&segment), &mut sink) {
                Ok(ReadStatus::Chunk) => {
                    assert_eq!(
                        provider.header_gain_facts(&segment).unwrap(),
                        Some(expected_gain.clone())
                    );
                    let active = bridge::optional_native_resource_accounting();
                    let serial = active["active"]["serial"].as_u64().unwrap();
                    if let Some(expected) = original {
                        assert_eq!(serial, expected)
                    } else {
                        original = Some(serial)
                    }
                    if mode == 1 || mode == 2 {
                        if mode == 1 {
                            allowed.store(false, Ordering::Release)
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
                        fault = Some(format!("{first:?}"));
                        settled = true;
                        break;
                    }
                    if mode == 3 && sink.pushes == 1 {
                        let mut second = bridge::DecoderProvider::with_runtime(
                            Authority(Arc::new(AtomicBool::new(true))),
                            runtime.clone(),
                        );
                        let refused = second
                            .inspect(import_source::identify(path).unwrap(), Default::default())
                            .err()
                            .unwrap();
                        assert_eq!(refused.diagnostic.cause, bridge::Cause::Limit);
                        assert_eq!(
                            bridge::optional_native_resource_accounting()["active"]["serial"],
                            serial
                        );
                    }
                }
                Ok(ReadStatus::VerifiedEnd { source_end }) => {
                    assert_eq!(
                        provider.header_gain_facts(&segment).unwrap(),
                        Some(expected_gain.clone())
                    );
                    assert_eq!(source_end, total);
                    assert_eq!(sink.at, total);
                    let completion = provider.optional_completion(segment.identity).unwrap();
                    assert_eq!(completion.observed_presentation_frames, total);
                    assert!(completion.trim_known);
                    ended = true;
                    settled = true;
                    break;
                }
                Err(e) => panic!("Actual ordinary Opus consume {e:?}"),
            }
        }
        assert!(settled, "Missing exact EOF or original sticky failure");
    }
    assert_eq!(source.decode_generation(), generation);
    source.retire().unwrap();
    drop(source);
    provider.unregister(segment.identity).unwrap();
    assert!(bridge::optional_native_resource_accounting()["active"].is_null());
    drop(fs::OpenOptions::new().write(true).open(path).unwrap());
    serde_json::json!({"case":case["id"],"force_f64":force,"target":target,"mode":mode,"frames":sink.at,
        "consumer_calls":sink.pushes,"verified_end":ended,"diagnostic":fault,"authenticated_gain_once":true,
        "original_owner_and_pin_returned":true,"passed":true})
}
fn run() -> Result<(), String> {
    unsafe { kouphonic::playback::runtime::initialize() };
    let runtime = kouphonic::playback::runtime::get();
    expected::check(&runtime);
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    if args.len() != 2 || args[0] != "--verify-opus" {
        return Err("Expected --verify-opus <workspace-root>".into());
    }
    let workspace = PathBuf::from(&args[1]);
    let executable = std::env::current_exe().map_err(|e| e.to_string())?;
    let root = executable.parent().ok_or("Executable root")?;
    let data = root.join("data");
    if data.exists() {
        return Err("Fresh executable-relative data required".into());
    }
    fs::create_dir(&data).map_err(|e| e.to_string())?;
    let inputs = data.join("input");
    fs::create_dir(&inputs).unwrap();
    let mut report = serde_json::json!({"passed":false,"suite":"R30_additive_native_firstEOS_and_continued_audio","set_id":runtime.set_id(),
        "policy":runtime.header_gain_policy().map(|p|p.policy_revision.get()),"rows":[],"input_configs":[],
        "case_matrix_sha256":kouphonic_ffmpeg_host::hash(MATRIX.as_bytes())?,"audio_endpoint_opened":false,
        "native_allocation_total_complete":false,"oracle_scope":"Exact direct-API routing; same libopus kernel, official quality separate. Not a new independent codec.",
        "host_conflict_firstEOS_segmented_page_controls":"Separate required controls; no coverage inferred from successful matrix"});
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        assert!(runtime.available(), "{:?}", runtime.unavailable_reason());
        assert_eq!(
            runtime.header_gain_policy().unwrap().policy_revision.get(),
            expected::revision()
        );
        report["loaded_modules"] = loaded(root);
        let matrix: serde_json::Value = serde_json::from_str(MATRIX).unwrap();
        let cases = matrix["cases"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["id"].as_str().unwrap().starts_with("boundary-"))
            .collect::<Vec<_>>();
        assert_eq!(cases.len(), 2);
        let mut generation = 1000;
        for case in cases {
            let encoded = checked(&workspace, &case["source"]);
            let reference = checked(&workspace, &case["reference"]);
            let oracle = Arc::new(
                reference
                    .chunks_exact(4)
                    .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
                    .collect::<Vec<_>>(),
            );
            assert_eq!(
                oracle.len() as u64,
                case["frames"].as_u64().unwrap() * case["channels"].as_u64().unwrap()
            );
            let path = inputs.join(format!("{}.opus", case["id"].as_str().unwrap()));
            let mut f = fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&path)
                .unwrap();
            f.write_all(&encoded).unwrap();
            f.sync_all().unwrap();
            drop(f);
            let mut targets = case["seek_targets"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_u64().unwrap())
                .collect::<Vec<_>>();
            targets.push(case["frames"].as_u64().unwrap() + 1);
            targets.sort_unstable();
            targets.dedup();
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
            if case["id"] == "encoded-c2-n32777-q960-canonical" {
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
            assert_eq!(fs::read(&path).unwrap(), encoded);
            report["input_configs"]
                .as_array_mut()
                .unwrap()
                .push(case.clone());
        }
    }));
    report["passed"] = serde_json::json!(result.is_ok());
    if let Err(e) = result {
        report["failure"] = serde_json::json!(
            e.downcast_ref::<String>()
                .cloned()
                .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or("non-string panic".into())
        );
    }
    fs::write(
        data.join("report.json"),
        serde_json::to_vec_pretty(&report).unwrap(),
    )
    .map_err(|e| e.to_string())?;
    if report["passed"] != true {
        return Err(report["failure"].to_string());
    }
    println!(
        "Ordinary Opus passed {} rows /2 packet-identical boundary configurations; no endpoint",
        report["rows"].as_array().unwrap().len()
    );
    Ok(())
}
fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1)
    }
}
