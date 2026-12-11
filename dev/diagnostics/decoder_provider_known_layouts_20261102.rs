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
#[path = "support/decoder_provider_wv_r75_20261102.rs"]
mod wv_r75;

const MATRIX: &str = include_str!(
    "../artifacts/playback-generalization-20261102-r1/integration/known-layout-provider-preparation-r217/MATRIX.json"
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
    let mut active_owner_quote = None;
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
        if target != 0 || mode == 4 {
            source.seek(fence(&segment), target).unwrap();
        }
        for step in 0..10000 {
            match source.consume(fence(&segment), &mut sink) {
                Ok(ReadStatus::Chunk) => {
                    if case["codec"] == "wavpack" && active_owner_quote.is_none() {
                        let current = bridge::optional_native_resource_accounting();
                        let quote = &current["active"];
                        assert_eq!(quote["kind"], "WavPack");
                        assert_eq!(quote["native_probe_codec_slots_reserved"], 0);
                        assert!(quote["native_selected_frame_payload_limit"].is_null());
                        assert!(quote["native_origin_seek_residual_wrapper_bytes"].is_null());
                        assert_eq!(
                            quote["guarded_wavpack_full_frame_envelope"]["one_full_frame_pool_unit_requested"],
                            4_722_448
                        );
                        if mode == 4 {
                            assert_eq!(
                                quote["guarded_wavpack_full_frame_envelope"]["origin_reserved"],
                                true
                            );
                        }
                        assert_eq!(quote["native_allocation_total_complete"], false);
                        active_owner_quote = Some(quote.clone());
                    }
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
                    assert!(matches!(mode, 0 | 4), "Fault carrier must fail before EOF");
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
    assert!(
        bridge::optional_native_resource_accounting()["active"].is_null(),
        "Original native token did not retire"
    );
    // No content is written. Successful opening proves the original pin retired.
    drop(fs::OpenOptions::new().write(true).open(path).unwrap());
    serde_json::json!({"case":case["id"],"target":target,"force_f64":force,"mode":mode,"accepted_frames":sink.at-start,"consumer_calls":sink.pushes,"decode_generation":frame,"diagnostic":diagnostic,"passed":true,"ordinary_provider":true,"read_only_pin_and_original_retirement":true,"active_owner_quote":active_owner_quote})
}
fn run() -> Result<(), String> {
    // Exact original startup before any UI/COM/private native loader.
    unsafe { kouphonic::playback::runtime::initialize() };
    let runtime = kouphonic::playback::runtime::get();
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    if args.len() != 2 || args[0] != "--verify-known-layouts" {
        return Err("Expected --verify-known-layouts <workspace-root>".into());
    }
    let workspace = PathBuf::from(&args[1]);
    let executable = std::env::current_exe().map_err(|e| e.to_string())?;
    let root = executable.parent().ok_or("Executable root")?;
    let data = root.join("data");
    if data.exists() {
        return Err("Fresh executable-relative data directory required".into());
    }
    fs::create_dir(&data).map_err(|e| e.to_string())?;
    let mut report = serde_json::json!({"passed":false,"suite":"R45_known_ALAC_WV_layouts_ordinary_provider","source_matrix_sha256":kouphonic_ffmpeg_host::hash(MATRIX.as_bytes())?,"set_id":runtime.set_id(),"available":runtime.available(),"policy":runtime.header_gain_policy().as_ref().map(|p|p.policy_revision.get()),"rows":[],"audio_endpoint_opened":false,"scope":"Real source authority/ordinary provider/native I32/ForceF64/count/seek/EOF and cooperative authority/cancel/lease controls; no output or process-memory claim"});
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        assert!(runtime.available(), "{}", runtime.unavailable_reason());
        assert_eq!(
            runtime.set_id(),
            "playback-generalization-20261102-successor-r10"
        );
        assert_eq!(runtime.production_mask(), 31);
        assert_eq!(
            runtime.header_gain_policy().unwrap().policy_revision.get(),
            15
        );
        report["loaded_modules"] = loaded(root);
        let cases: Vec<serde_json::Value> = serde_json::from_str(MATRIX).unwrap();
        assert_eq!(cases.len(), 154);
        let mut generation = 100;
        let mut expected_rows = 0;
        for case in &cases {
            let bytes = admitted(&workspace, &case["media"]);
            let raw = admitted(&workspace, &case["original_integer_PCM"]);
            assert_eq!(raw.len() % 4, 0);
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
                    expected_rows += 1;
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
            expected_rows += 1;
            // Separate long original carriers exercise real authority/cancel
            // failures after a successful consumer publication.
            if case["id"] == "alac-c8-maskff-b24-n32777"
                || case["id"] == "wavpack-c18-mask3ffff-b32-n32777"
            {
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
                    expected_rows += 1;
                }
            }
            if case["id"] == "wavpack-c18-mask3ffff-b32-n32777" {
                for force in [false, true] {
                    generation += 1;
                    report["rows"].as_array_mut().unwrap().push(qualified_leg(
                        runtime.clone(),
                        &path,
                        original.clone(),
                        case,
                        0,
                        force,
                        generation,
                        4,
                    ));
                    expected_rows += 1;
                }
            }
            assert_eq!(
                fs::read(&path).unwrap(),
                bytes,
                "Generated input content changed"
            );
        }
        assert_eq!(report["rows"].as_array().unwrap().len(), expected_rows);
        assert_eq!(expected_rows, 2008);
        report["configurations"] = cases.len().into();
        report["passed"] = true.into();
    }));
    if result.is_err() {
        report["failure"] = "Assertion/panic; preserve selected image/log/partial report".into();
    }
    use std::io::Write;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(data.join("report.json"))
        .map_err(|e| e.to_string())?;
    file.write_all(serde_json::to_vec_pretty(&report).unwrap().as_slice())
        .map_err(|e| e.to_string())?;
    file.sync_all().map_err(|e| e.to_string())?;
    if result.is_err() {
        return Err("Known-layout provider assertion failed".into());
    }
    println!(
        "{} actual ordinary-provider rows passed; no endpoint",
        report["rows"].as_array().unwrap().len()
    );
    Ok(())
}
fn main() {
    let result =
        if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--verify-wv-r75")) {
            wv_r75::run()
        } else {
            run()
        };
    if let Err(error) = result {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
