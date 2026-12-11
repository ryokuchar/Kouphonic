//! GPL-3.0-only. Ordinary provider qualification; I registers/builds/stages this target.
//! Original startup gate, real identified read-only source and source-derived decision.
//! No endpoint, runtime override, profile permit or adapter rlib substitute.
use kouphonic::playback::{output_policy as policy, typed_transport as transport};
use kouphonic::{decoder_provider as bridge, import_source, pcm, processing};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use transport::worker::{ChunkConsumer, Provider, ReadFailure, ReadStatus, SourceFence};

const MATRIX: &str = include_str!(
    "../artifacts/playback-generalization-20261102-r1/integration/alac-program-provider-cases-r113/CASES_R2.json"
);

struct Authority(Arc<AtomicBool>);
impl bridge::Authority for Authority {
    fn validate(&mut self, _: &transport::worker::Segment) -> bridge::Result<()> {
        if self.0.load(Ordering::Acquire) {
            Ok(())
        } else {
            Err(bridge::Error {
                fault: transport::SourceFault::SourceChanged,
                diagnostic: bridge::Diagnostic {
                    cause: bridge::Cause::Stale,
                    os_code: None,
                    detail: "Revoked generated qualification source".into(),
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
fn fence(s: &transport::worker::Segment) -> SourceFence {
    SourceFence {
        identity: s.identity,
        decode_generation: s.decode_generation,
    }
}
fn decision(spec: pcm::StreamSpec, force: bool) -> policy::Decision {
    policy::shared_decision(
        policy::EndpointKey {
            id: "generated-no-device".into(),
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
                pcm::Encoding::Pcm32
            },
            policy::HeaderForm::Extensible,
        )
        .unwrap()
        .wire(),
    )
    .unwrap()
}
fn control(s: &transport::worker::Segment) -> Arc<transport::Control> {
    let (_, _, c) = transport::transport(
        &s.decision,
        transport::Fence {
            epoch: s.identity.output_epoch,
            device: 9,
            session: 7,
            settings: 13,
        },
        128,
        128,
    )
    .unwrap();
    c
}
fn value<T: Copy>(
    samples: &pcm::Samples<'_, T>,
    frame: usize,
    channel: usize,
    channels: usize,
) -> T {
    match samples {
        pcm::Samples::Interleaved(v) => v[frame * channels + channel],
        pcm::Samples::Planar(p) => p[channel][frame],
    }
}
struct Sink {
    original: Arc<Vec<i32>>,
    at: u64,
    channels: usize,
    force: bool,
    identity: pcm::Identity,
    pushes: usize,
}
impl ChunkConsumer for Sink {
    fn push(&mut self, input: processing::Input<'_>) -> transport::Result<()> {
        assert_eq!(input.identity, self.identity);
        assert_eq!(input.source_start, self.at);
        assert!(input.frames > 0 && input.frames <= 512);
        assert_eq!(input.spec.layout.channels(), self.channels);
        assert!(matches!(input.spec.native, pcm::NativeSample::Integer(_)));
        for n in 0..input.frames {
            for c in 0..self.channels {
                let expected = self.original[(self.at as usize + n) * self.channels + c];
                match &input.samples {
                    processing::SuppliedSamples::I32(samples) => {
                        assert!(!self.force);
                        assert_eq!(value(samples, n, c, self.channels), expected);
                    }
                    processing::SuppliedSamples::F64(samples) => {
                        assert!(self.force);
                        assert_eq!(
                            value(samples, n, c, self.channels).to_bits(),
                            (f64::from(expected) / 2147483648.0).to_bits()
                        );
                    }
                    _ => panic!("Unqualified scalar detour"),
                }
            }
        }
        self.at += input.frames as u64;
        self.pushes += 1;
        Ok(())
    }
}
fn admitted(root: &Path, record: &serde_json::Value) -> Vec<u8> {
    let path = root.join(record["path"].as_str().unwrap());
    let bytes = fs::read(path).unwrap();
    assert_eq!(bytes.len() as u64, record["bytes"].as_u64().unwrap());
    assert!(
        kouphonic_ffmpeg_host::hash(&bytes)
            .unwrap()
            .eq_ignore_ascii_case(record["sha256"].as_str().unwrap())
    );
    bytes
}
fn loaded(root: &Path) -> serde_json::Value {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
    let approval = kouphonic_ffmpeg_host::approved().unwrap();
    let mut rows = Vec::new();
    for node in approval.nodes {
        let name = node.name.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
        let handle = unsafe { GetModuleHandleW(name.as_ptr()) };
        assert!(!handle.is_null());
        let mut buffer = vec![0u16; 32768];
        let n = unsafe { GetModuleFileNameW(handle, buffer.as_mut_ptr(), buffer.len() as u32) }
            as usize;
        assert!(n > 0 && n < buffer.len());
        let actual =
            fs::canonicalize(PathBuf::from(std::ffi::OsString::from_wide(&buffer[..n]))).unwrap();
        let expected = fs::canonicalize(root.join("native/ffmpeg").join(&node.name)).unwrap();
        let bytes = fs::read(&actual).unwrap();
        let hash = kouphonic_ffmpeg_host::hash(&bytes).unwrap();
        assert_eq!(actual, expected);
        assert_eq!(bytes.len() as u64, node.bytes);
        assert!(hash.eq_ignore_ascii_case(&node.sha256));
        rows.push(
            serde_json::json!({"name":node.name,"path":actual,"bytes":bytes.len(),"sha256":hash}),
        );
    }
    assert_eq!(rows.len(), 4);
    serde_json::json!(rows)
}
fn qualified_leg(
    runtime: Arc<bridge::OptionalRuntime>,
    path: &Path,
    original: Arc<Vec<i32>>,
    case: &serde_json::Value,
    target: u64,
    force: bool,
    generation: u64,
    mode: u8,
) -> serde_json::Value {
    let allowed = Arc::new(AtomicBool::new(true));
    let mut provider = bridge::DecoderProvider::with_runtime(Authority(allowed.clone()), runtime);
    let inspected = provider
        .inspect(import_source::identify(path).unwrap(), Default::default())
        .unwrap();
    let facts = inspected.optional_technical().unwrap();
    let expected = &case["expected_spec"];
    let total = expected["count"].as_u64().unwrap();
    let channels = expected["channels"].as_u64().unwrap() as usize;
    assert_eq!(facts.rate as u64, expected["rate"].as_u64().unwrap());
    assert_eq!(facts.mask as u64, expected["mask"].as_u64().unwrap());
    assert_eq!(facts.exact_total, Some(total));
    assert!(facts.trim_known);
    let pcm::NativeSample::Integer(integer) = facts.native else {
        panic!("Original integer source required")
    };
    assert_eq!(
        u64::from(integer.valid_bits()),
        expected["valid_bits"].as_u64().unwrap()
    );
    assert!(inspected.header_gain_facts().is_none());
    let spec = inspected.spec().unwrap();
    let segment = provider
        .register(inspected, stamp(generation), decision(spec, force))
        .unwrap();
    let cancel = control(&segment);
    let mut source = provider
        .open(&segment, cancel.cancellation(segment.identity.output_epoch))
        .unwrap();
    let frame = source.decode_generation();
    assert_eq!(frame, generation);
    // Opening for write without writing/truncating must fail while the original
    // read-only source/inspection pins are alive. Generated inputs only.
    assert!(fs::OpenOptions::new().write(true).open(path).is_err());
    let start = if target > total { 0 } else { target };
    let mut sink = Sink {
        original,
        at: start,
        channels,
        force,
        identity: segment.identity,
        pushes: 0,
    };
    let mut diagnostic = None;
    if target > total {
        assert!(source.seek(fence(&segment), target).is_err());
        assert_eq!(source.decode_generation(), frame);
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
        for step in 0..10000 {
            match source.consume(fence(&segment), &mut sink) {
                Ok(ReadStatus::Chunk) => {
                    if matches!(mode, 1 | 2) {
                        assert!(sink.pushes > 0);
                        let pushes = sink.pushes;
                        let at = sink.at;
                        if mode == 1 {
                            allowed.store(false, Ordering::Release);
                        } else {
                            cancel.request(segment.identity.output_epoch + 1).unwrap();
                        }
                        assert!(matches!(
                            source.consume(fence(&segment), &mut sink),
                            Err(ReadFailure::Source(_))
                        ));
                        assert_eq!((sink.at, sink.pushes), (at, pushes));
                        assert_eq!(source.decode_generation(), frame);
                        let first = provider.diagnostic(segment.identity).unwrap();
                        diagnostic = Some(format!("{first:?}"));
                        assert_eq!(
                            first.cause,
                            if mode == 1 {
                                bridge::Cause::Stale
                            } else {
                                bridge::Cause::Canceled
                            }
                        );
                        assert!(matches!(
                            source.consume(fence(&segment), &mut sink),
                            Err(ReadFailure::Source(_))
                        ));
                        assert_eq!((sink.at, sink.pushes), (at, pushes));
                        assert_eq!(provider.diagnostic(segment.identity), Some(first));
                        break;
                    }
                }
                Ok(ReadStatus::VerifiedEnd { source_end }) => {
                    assert_eq!(mode, 0, "Fault carrier must fail before EOF");
                    assert_eq!(source_end, total);
                    assert_eq!(sink.at, total);
                    let end = provider.optional_completion(segment.identity).unwrap();
                    assert_eq!(end.observed_presentation_frames, total);
                    assert!(end.trim_known);
                    break;
                }
                Err(error) if mode == 3 => {
                    assert!(matches!(error, ReadFailure::Source(_)));
                    assert_eq!(
                        sink.at,
                        case["mutation"]["expected_prior_frames"].as_u64().unwrap()
                    );
                    assert!(sink.pushes > 0);
                    let before = (sink.at, sink.pushes);
                    let first = provider.diagnostic(segment.identity).unwrap();
                    diagnostic = Some(format!("{first:?}"));
                    assert!(matches!(
                        source.consume(fence(&segment), &mut sink),
                        Err(ReadFailure::Source(_))
                    ));
                    assert_eq!((sink.at, sink.pushes), before);
                    assert_eq!(source.decode_generation(), frame);
                    assert_eq!(provider.diagnostic(segment.identity), Some(first));
                    assert!(provider.completion(segment.identity).is_none());
                    break;
                }
                Err(error) => panic!("Actual provider consume failed {error:?}"),
            }
            assert!(step < 9999, "Missing actual EOF");
        }
    }
    source.retire().unwrap();
    drop(source);
    provider.unregister(segment.identity).unwrap();
    // No content is written. Successful opening proves the original pin retired.
    drop(fs::OpenOptions::new().write(true).open(path).unwrap());
    serde_json::json!({"case":case["id"],"target":target,"force_f64":force,"mode":mode,"accepted_frames":sink.at-start,"consumer_calls":sink.pushes,"decode_generation":frame,"diagnostic":diagnostic,"passed":true,"ordinary_provider":true,"read_only_pin_and_original_retirement":true})
}

fn negative_leg(
    runtime: Arc<bridge::OptionalRuntime>,
    path: &Path,
    original: Arc<Vec<i32>>,
    case: &serde_json::Value,
    generation: u64,
) -> serde_json::Value {
    let expected = match case["expected_cause"].as_str().unwrap() {
        "Limit" => bridge::Cause::Limit,
        "Unsupported" => bridge::Cause::Unsupported,
        "Malformed" => bridge::Cause::Malformed,
        _ => panic!("Unknown negative class"),
    };
    let mut provider =
        bridge::DecoderProvider::with_runtime(Authority(Arc::new(AtomicBool::new(true))), runtime);
    let mut prior_frames = 0;
    let mut prior_calls = 0;
    let diagnostic =
        match provider.inspect(import_source::identify(path).unwrap(), Default::default()) {
            Err(e) => e.diagnostic,
            Ok(inspected) => {
                let channels = inspected.spec().unwrap().layout.channels();
                let spec = inspected.spec().unwrap();
                let segment = provider
                    .register(inspected, stamp(generation), decision(spec, true))
                    .unwrap();
                let cancel = control(&segment);
                let mut source = provider
                    .open(&segment, cancel.cancellation(segment.identity.output_epoch))
                    .unwrap();
                let mut sink = Sink {
                    original,
                    at: 0,
                    channels,
                    force: true,
                    identity: segment.identity,
                    pushes: 0,
                };
                let mut found = None;
                for _ in 0..10000 {
                    match source.consume(fence(&segment), &mut sink) {
                        Ok(ReadStatus::Chunk) => (),
                        Ok(ReadStatus::VerifiedEnd { .. }) => {
                            panic!("Negative ALAC program reported EOF: {}", case["id"])
                        }
                        Err(ReadFailure::Source(_)) => {
                            let first = provider.diagnostic(segment.identity).unwrap();
                            let before = (sink.at, sink.pushes);
                            assert!(matches!(
                                source.consume(fence(&segment), &mut sink),
                                Err(ReadFailure::Source(_))
                            ));
                            assert_eq!(provider.diagnostic(segment.identity), Some(first.clone()));
                            assert_eq!((sink.at, sink.pushes), before);
                            assert_eq!(source.decode_generation(), generation);
                            assert!(provider.completion(segment.identity).is_none());
                            found = Some(first);
                            break;
                        }
                        Err(e) => panic!("Unexpected negative owner error {e:?}"),
                    }
                }
                prior_frames = sink.at;
                prior_calls = sink.pushes;
                let first = found.expect("No typed failure within bounded negative carrier");
                source.retire().unwrap();
                drop(source);
                provider.unregister(segment.identity).unwrap();
                first
            }
        };
    assert_eq!(
        diagnostic.cause, expected,
        "Ordinary negative class {}: {diagnostic:?}",
        case["id"]
    );
    drop(provider);
    assert!(bridge::optional_native_resource_accounting()["active"].is_null());
    drop(fs::OpenOptions::new().write(true).open(path).unwrap());
    serde_json::json!({"case":case["id"],"negative":true,"expected_cause":case["expected_cause"],"diagnostic":format!("{diagnostic:?}"),"prior_frames":prior_frames,"prior_consumer_calls":prior_calls,"original_owner_and_pin_returned":true,"passed":true})
}
fn run() -> Result<(), String> {
    unsafe { kouphonic::playback::runtime::initialize() };
    let runtime = kouphonic::playback::runtime::get();
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    if args.len() != 2
        || (args[0] != "--verify-alac-program" && args[0] != "--verify-alac-program-negatives")
    {
        return Err("Expected --verify-alac-program[-negatives] <workspace-root>".into());
    }
    let negatives_only = args[0] == "--verify-alac-program-negatives";
    let workspace = PathBuf::from(&args[1]);
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let root = exe.parent().ok_or("Executable root")?;
    let data = root.join("data");
    if data.exists() {
        return Err("Fresh executable-relative data required".into());
    }
    fs::create_dir(&data).map_err(|e| e.to_string())?;
    let mut report = serde_json::json!({"passed":false,"suite":"D32_ALAC_selected_program_ordinary_provider","source_matrix_sha256":kouphonic_ffmpeg_host::hash(MATRIX.as_bytes())?,"set_id":runtime.set_id(),"policy":runtime.header_gain_policy().map(|p|p.policy_revision.get()),"rows":[],"input_configs":[],"negative":[],"audio_endpoint_opened":false,"native_allocation_total_complete":false,"unique_encoded_payloads":24,"new_encoder_outputs":6,"scope":"Exact authored integer PCM/nativeI32/F64 prefix/suffix/actualEOF/typed-negative/owner; selected program does not authenticate excluded physical packets"});
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        assert!(runtime.available(), "{}", runtime.unavailable_reason());
        assert_eq!(
            runtime.set_id(),
            "playback-generalization-20261102-successor-r6"
        );
        assert_eq!(
            runtime.header_gain_policy().unwrap().policy_revision.get(),
            13
        );
        report["loaded_modules"] = loaded(root);
        let matrix: serde_json::Value = serde_json::from_str(MATRIX).unwrap();
        let positives = matrix["positives"].as_array().unwrap();
        let negatives = matrix["negatives"].as_array().unwrap();
        assert_eq!(positives.len(), 208);
        assert_eq!(negatives.len(), 64);
        let mut generation = 1000;
        report["negative_only_selection"] = serde_json::json!(negatives_only);
        for case in positives.iter().filter(|_| !negatives_only) {
            let bytes = admitted(&workspace, &case["media"]);
            let raw = admitted(&workspace, &case["original_integer_PCM"]);
            let original = Arc::new(
                raw.chunks_exact(4)
                    .map(|b| i32::from_le_bytes(b.try_into().unwrap()))
                    .collect::<Vec<_>>(),
            );
            let path = workspace.join(case["media"]["path"].as_str().unwrap());
            for force in [false, true] {
                for target in case["seek_expectations"].as_array().unwrap() {
                    generation += 1;
                    report["rows"].as_array_mut().unwrap().push(qualified_leg(
                        runtime.clone(),
                        &path,
                        original.clone(),
                        case,
                        target["target"].as_u64().unwrap(),
                        force,
                        generation,
                        0,
                    ));
                }
            }
            generation += 1;
            report["rows"].as_array_mut().unwrap().push(qualified_leg(
                runtime.clone(),
                &path,
                original.clone(),
                case,
                case["past_end"].as_u64().unwrap(),
                true,
                generation,
                0,
            ));
            if case["R32_source_case"]["terminal_packet_tail_frames"] == 4095 {
                for mode in [1, 2] {
                    generation += 1;
                    report["rows"].as_array_mut().unwrap().push(qualified_leg(
                        runtime.clone(),
                        &path,
                        original.clone(),
                        case,
                        0,
                        true,
                        generation,
                        mode,
                    ));
                }
            }
            assert_eq!(fs::read(&path).unwrap(), bytes);
            assert!(bridge::optional_native_resource_accounting()["active"].is_null());
            report["input_configs"]
                .as_array_mut()
                .unwrap()
                .push(case.clone());
        }
        for case in negatives {
            let bytes = admitted(&workspace, &case["media"]);
            let raw = admitted(&workspace, &case["original_integer_PCM"]);
            let original = Arc::new(
                raw.chunks_exact(4)
                    .map(|b| i32::from_le_bytes(b.try_into().unwrap()))
                    .collect(),
            );
            let path = workspace.join(case["media"]["path"].as_str().unwrap());
            generation += 1;
            report["negative"]
                .as_array_mut()
                .unwrap()
                .push(negative_leg(
                    runtime.clone(),
                    &path,
                    original,
                    case,
                    generation,
                ));
            assert_eq!(fs::read(&path).unwrap(), bytes);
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
        "Ordinary ALAC program passed {}rows/{}positive configurations plus{}typed negatives; no endpoint",
        report["rows"].as_array().unwrap().len(),
        report["input_configs"].as_array().unwrap().len(),
        report["negative"].as_array().unwrap().len()
    );
    Ok(())
}
fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1)
    }
}
