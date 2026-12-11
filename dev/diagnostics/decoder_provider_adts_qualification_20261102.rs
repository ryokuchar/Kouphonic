//! GPL-3.0-only. Exact ordinary-provider D12/owner proof; generated CC0 sources.
//! No endpoint, UI window, backend override or native admission substitute.
#[path = "support/decoder_provider_id3_footer_20261102.rs"]
mod footer;
#[path = "support/decoder_provider_adts_r73_20261102.rs"]
mod r73;
use kouphonic::playback::{output_policy as policy, typed_transport as t};
use kouphonic::{decoder_provider as bridge, import_source, pcm, processing};
use std::{
    fs,
    io::{Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use t::worker::{ChunkConsumer, Provider, ReadFailure, ReadStatus, SourceFence};

const MANIFEST: &str = include_str!(
    "../fixtures/decoder-d0405-fixtures-r3/manifest.json"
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
struct Sink {
    oracle: Arc<Vec<f32>>,
    at: u64,
    channels: usize,
    force: bool,
    identity: pcm::Identity,
    pushes: usize,
    max_error: f64,
    exact_reference: bool,
}
impl ChunkConsumer for Sink {
    fn push(&mut self, input: processing::Input<'_>) -> t::Result<()> {
        assert_eq!(input.identity, self.identity);
        assert_eq!(input.source_start, self.at);
        assert!(input.frames > 0 && input.frames <= 512);
        assert_eq!(input.spec.native, pcm::NativeSample::F32);
        assert_eq!(input.spec.layout.channels(), self.channels);
        for frame in 0..input.frames {
            for channel in 0..self.channels {
                let expected =
                    f64::from(self.oracle[(self.at as usize + frame) * self.channels + channel]);
                let actual = match &input.samples {
                    processing::SuppliedSamples::F32(samples) => {
                        assert!(!self.force);
                        let v = value(samples, frame, channel, self.channels);
                        if self.exact_reference {
                            assert_eq!(v.to_bits(), (expected as f32).to_bits());
                        }
                        f64::from(v)
                    }
                    processing::SuppliedSamples::F64(samples) => {
                        assert!(self.force);
                        let v = value(samples, frame, channel, self.channels);
                        if self.exact_reference {
                            assert_eq!(v.to_bits(), expected.to_bits());
                        }
                        assert_eq!(v, (v as f32) as f64);
                        v
                    }
                    _ => panic!("Unqualified ADTS scalar detour"),
                };
                let error = (actual - expected).abs();
                self.max_error = self.max_error.max(error);
                assert!(
                    error <= 4e-5,
                    "Independent FAAD error {error} at sample {}",
                    (self.at as usize + frame) * self.channels + channel
                );
            }
        }
        self.at += input.frames as u64;
        self.pushes += 1;
        Ok(())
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
fn admitted(root: &Path, name: &str, manifest: &serde_json::Value) -> Vec<u8> {
    let row = manifest["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["path"] == name)
        .unwrap();
    let bytes = fs::read(root.join(name)).unwrap();
    assert_eq!(bytes.len() as u64, row["bytes"].as_u64().unwrap());
    assert!(
        kouphonic_ffmpeg_host::hash(&bytes)
            .unwrap()
            .eq_ignore_ascii_case(row["sha256"].as_str().unwrap())
    );
    bytes
}
fn fixture(root: &Path, name: &str, audio: &[u8], tag: Option<(u8, u32)>) -> PathBuf {
    let path = root.join(name);
    let mut file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&path)
        .unwrap();
    if let Some((version, body)) = tag {
        let mut header = [b'I', b'D', b'3', version, 0, 0, 0, 0, 0, 0];
        for i in 0..4 {
            header[9 - i] = ((body >> (i * 7)) & 127) as u8;
        }
        if body > 1024 * 1024 {
            use std::os::windows::io::AsRawHandle;
            // SDK CTL_CODE(FILE_DEVICE_FILE_SYSTEM,49,METHOD_BUFFERED,FILE_SPECIAL_ACCESS).
            // Only this fresh generated fixture is marked sparse; no OS policy changes.
            let mut returned = 0u32;
            let ok = unsafe {
                windows_sys::Win32::System::IO::DeviceIoControl(
                    file.as_raw_handle().cast(),
                    (9 << 16) | (49 << 2),
                    std::ptr::null(),
                    0,
                    std::ptr::null_mut(),
                    0,
                    &mut returned,
                    std::ptr::null_mut(),
                )
            };
            assert_ne!(
                ok,
                0,
                "Sparse generated fixture: {}",
                std::io::Error::last_os_error()
            );
        }
        file.write_all(&header).unwrap();
        file.seek(SeekFrom::Start(10 + u64::from(body))).unwrap();
    }
    file.write_all(audio).unwrap();
    file.sync_all().unwrap();
    drop(file);
    path
}
fn leg(
    runtime: Arc<bridge::OptionalRuntime>,
    path: &Path,
    oracle: Arc<Vec<f32>>,
    rate: u32,
    channels: usize,
    force: bool,
    target: u64,
    generation: u64,
    mode: u8,
) -> serde_json::Value {
    leg_with_reference(
        runtime, path, oracle, rate, channels, force, target, generation, mode, false,
    )
}
fn leg_with_reference(
    runtime: Arc<bridge::OptionalRuntime>,
    path: &Path,
    oracle: Arc<Vec<f32>>,
    rate: u32,
    channels: usize,
    force: bool,
    target: u64,
    generation: u64,
    mode: u8,
    exact_reference: bool,
) -> serde_json::Value {
    let total = (oracle.len() / channels) as u64;
    let allowed = Arc::new(AtomicBool::new(true));
    let mut provider =
        bridge::DecoderProvider::with_runtime(Authority(allowed.clone()), runtime.clone());
    let inspected = provider
        .inspect(import_source::identify(path).unwrap(), Default::default())
        .unwrap();
    assert!(
        bridge::optional_native_resource_accounting()["active"].is_null(),
        "Probe must return original native owner"
    );
    let facts = inspected.optional_technical().unwrap();
    assert_eq!(
        (facts.rate, facts.mask, facts.native),
        (
            rate,
            if channels == 1 { 4 } else { 3 },
            pcm::NativeSample::F32
        )
    );
    assert_eq!(facts.exact_total, None);
    assert!(!facts.trim_known);
    assert!(inspected.header_gain_facts().is_none());
    let spec = inspected.spec().unwrap();
    let segment = provider
        .register(inspected, stamp(generation), decision(spec, force))
        .unwrap();
    let cancel = control(&segment);
    let mut source = provider
        .open(&segment, cancel.cancellation(segment.identity.output_epoch))
        .unwrap();
    let initial = bridge::optional_native_resource_accounting();
    // Provider open owns the original pending file/storage; native setup is lazy
    // until first consume or the initial positioned seek.
    assert!(initial["active"].is_null());
    assert!(fs::OpenOptions::new().write(true).open(path).is_err());
    let mut sink = Sink {
        oracle,
        at: if target > total { 0 } else { target },
        channels,
        force,
        identity: segment.identity,
        pushes: 0,
        max_error: 0.0,
        exact_reference,
    };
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
        // Failed initial seek destroys its local unpublished Session by RAII.
        assert!(bridge::optional_native_resource_accounting()["active"].is_null());
    } else {
        if target != 0 {
            source.seek(fence(&segment), target).unwrap();
        } else {
            assert!(matches!(
                source.consume(fence(&segment), &mut sink),
                Ok(ReadStatus::Chunk)
            ));
        }
        let acquired = bridge::optional_native_resource_accounting();
        if exact_reference {
            assert_eq!(
                acquired["active"]["native_rust_original_session_backing_bytes"],
                1272
            );
            assert_eq!(
                acquired["active"]["native_rust_current_and_origin_residual_io_peak_bytes"],
                1856
            );
        }
        let original_serial = acquired["active"]["serial"].as_u64().unwrap();
        serial = Some(original_serial);
        assert_eq!(acquired["active"]["phase"], "Selected");
        if mode == 3 {
            let mut second = bridge::DecoderProvider::with_runtime(
                Authority(Arc::new(AtomicBool::new(true))),
                runtime,
            );
            let refused = second
                .inspect(import_source::identify(path).unwrap(), Default::default())
                .err()
                .unwrap();
            assert_eq!(refused.diagnostic.cause, bridge::Cause::Limit);
            assert_eq!(
                bridge::optional_native_resource_accounting()["active"]["serial"],
                original_serial
            );
        }
        let mut settled = false;
        for _ in 0..10000 {
            match source.consume(fence(&segment), &mut sink) {
                Ok(ReadStatus::Chunk) => {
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
                        assert_eq!((sink.at, sink.pushes), before);
                        let first = provider.diagnostic(segment.identity).unwrap();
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
                        assert_eq!(provider.diagnostic(segment.identity), Some(first.clone()));
                        assert_eq!((sink.at, sink.pushes), before);
                        diagnostic = Some(format!("{first:?}"));
                        settled = true;
                        break;
                    }
                }
                Ok(ReadStatus::VerifiedEnd { source_end }) => {
                    assert_eq!(source_end, total);
                    assert_eq!(sink.at, total);
                    let end = provider.optional_completion(segment.identity).unwrap();
                    assert_eq!(end.observed_presentation_frames, total);
                    assert!(!end.trim_known);
                    settled = true;
                    break;
                }
                Err(error) => panic!("Ordinary ADTS consume {error:?}"),
            }
        }
        assert!(settled, "Missing exact EOF/fault");
    }
    assert_eq!(source.decode_generation(), generation);
    if let Some(serial) = serial {
        assert_eq!(
            bridge::optional_native_resource_accounting()["active"]["serial"],
            serial
        );
    }
    source.retire().unwrap();
    drop(source);
    provider.unregister(segment.identity).unwrap();
    assert!(bridge::optional_native_resource_accounting()["active"].is_null());
    drop(fs::OpenOptions::new().write(true).open(path).unwrap());
    serde_json::json!({"file":path.file_name().unwrap().to_string_lossy(),"force_f64":force,"target":target,"mode":mode,
        "frames":sink.at,"consumer_calls":sink.pushes,"max_abs_FAAD_error":sink.max_error,"diagnostic":diagnostic,
        "unknown_trim_preserved":true,"exact_native_f32_or_widened_f64_bits":exact_reference,"original_native_slot_and_file_pin_returned":true,"passed":true})
}
fn run() -> Result<(), String> {
    unsafe { kouphonic::playback::runtime::initialize() };
    let runtime = kouphonic::playback::runtime::get();
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    if args.len() != 2 || args[0] != "--verify-adts" {
        return Err("Expected --verify-adts <workspace-root>".into());
    }
    let workspace = PathBuf::from(&args[1]);
    let executable = std::env::current_exe().map_err(|e| e.to_string())?;
    let root = executable.parent().ok_or("Executable root")?;
    let data = root.join("data");
    if data.exists() {
        return Err("Fresh executable-relative data required".into());
    }
    fs::create_dir(&data).map_err(|e| e.to_string())?;
    let sources = data.join("input");
    fs::create_dir(&sources).map_err(|e| e.to_string())?;
    let mut report = serde_json::json!({"passed":false,"suite":"D12_ordinary_provider_ID3_ADTS","available":runtime.available(),
        "set_id":runtime.set_id(),"policy":runtime.header_gain_policy().map(|p|p.policy_revision.get()),
        "source_manifest_sha256":kouphonic_ffmpeg_host::hash(MANIFEST.as_bytes())?,"rows":[],"input_configs":[],"short_raw_refusals":[],
        "audio_endpoint_opened":false,"native_allocation_total_complete":false,
        "scope":"Real ordinary provider/identified read-only generated sources, FAAD reference, F32/ForceF64/seek/EOF/lease/authority/cancel/native-owner controls; no Application output"});
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        assert!(runtime.available(), "{}", runtime.unavailable_reason());
        assert_eq!(
            runtime.set_id(),
            "playback-generalization-20261102-successor-r3"
        );
        assert_eq!(runtime.production_mask(), 31);
        assert_eq!(
            runtime.header_gain_policy().unwrap().policy_revision.get(),
            10
        );
        report["loaded_modules"] = loaded(root);
        let manifest: serde_json::Value = serde_json::from_str(MANIFEST).unwrap();
        let fixtures = workspace
            .join("dev/fixtures/decoder-d0405-fixtures-r3");
        let mut generation = 3000;
        let mut originals = 0;
        for case in manifest["cases"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|case| case["lane"] == "adts")
        {
            let name = case["file"].as_str().unwrap();
            let rate = case["rate"].as_u64().unwrap() as u32;
            let channels = case["channels"].as_u64().unwrap() as usize;
            let audio = admitted(&fixtures, name, &manifest);
            let raw = admitted(&fixtures, case["oracle"].as_str().unwrap(), &manifest);
            let oracle = Arc::new(
                raw.chunks_exact(4)
                    .map(|bytes| f32::from_le_bytes(bytes.try_into().unwrap()))
                    .collect::<Vec<_>>(),
            );
            let total = (oracle.len() / channels) as u64;
            assert_eq!(total, case["frames"].as_u64().unwrap());
            let mut tags = vec![None];
            for version in [2, 3, 4] {
                for body in [0, 513] {
                    tags.push(Some((version, body)));
                }
            }
            if channels == 2 && rate == 48000 {
                tags.push(Some((4, 268435455)));
            }
            for tag in tags {
                let suffix = tag.map_or("raw".to_string(), |(version, body)| {
                    format!("id3v{version}-body{body}")
                });
                let path = fixture(
                    &sources,
                    &format!("c{channels}-r{rate}-{suffix}.aac"),
                    &audio,
                    tag,
                );
                report["input_configs"].as_array_mut().unwrap().push(serde_json::json!({"file":path.file_name().unwrap().to_string_lossy(),"rate":rate,"channels":channels,"tag":tag,"audio_sha256":kouphonic_ffmpeg_host::hash(&audio).unwrap(),"reference_sha256":kouphonic_ffmpeg_host::hash(&raw).unwrap()}));
                for force in [false, true] {
                    for target in [0, 1, 1023, 1024, total - 1, total, total + 1] {
                        generation += 1;
                        report["rows"].as_array_mut().unwrap().push(leg(
                            runtime.clone(),
                            &path,
                            oracle.clone(),
                            rate,
                            channels,
                            force,
                            target,
                            generation,
                            0,
                        ));
                    }
                }
                if channels == 2 && rate == 48000 && tag == Some((4, 513)) {
                    for mode in [1, 2, 3] {
                        generation += 1;
                        report["rows"].as_array_mut().unwrap().push(leg(
                            runtime.clone(),
                            &path,
                            oracle.clone(),
                            rate,
                            channels,
                            true,
                            0,
                            generation,
                            mode,
                        ));
                    }
                }
            }
            assert_eq!(admitted(&fixtures, name, &manifest), audio);
            assert_eq!(
                admitted(&fixtures, case["oracle"].as_str().unwrap(), &manifest),
                raw
            );
            originals += 1;
        }
        assert_eq!(originals, 24);
        assert_eq!(report["input_configs"].as_array().unwrap().len(), 169);
        assert_eq!(report["rows"].as_array().unwrap().len(), 2369);
        let audio = admitted(&fixtures, "adts-c2-r48000.aac", &manifest);
        for length in 7..=9 {
            let path = fixture(
                &sources,
                &format!("short-raw-{length}.aac"),
                &audio[..length],
                None,
            );
            let mut provider = bridge::DecoderProvider::with_runtime(
                Authority(Arc::new(AtomicBool::new(true))),
                runtime.clone(),
            );
            let error = provider
                .inspect(import_source::identify(&path).unwrap(), Default::default())
                .err()
                .expect("Truncated coded frame admitted");
            assert!(matches!(
                error.diagnostic.cause,
                bridge::Cause::Malformed | bridge::Cause::Io
            ));
            assert!(bridge::optional_native_resource_accounting()["active"].is_null());
            report["short_raw_refusals"].as_array_mut().unwrap().push(serde_json::json!({"bytes":length,"error":format!("{error:?}"),"native_owner_returned":true}));
        }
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
    println!("D12 ordinary provider passed2369rows/169fresh source configurations; no endpoint");
    Ok(())
}
fn main() {
    let result = if std::env::args_os().nth(1).as_deref()
        == Some(std::ffi::OsStr::new("--verify-adts-r73"))
    {
        r73::run()
    } else if std::env::args_os().nth(1).as_deref()
        == Some(std::ffi::OsStr::new("--verify-id3-footer"))
    {
        footer::run()
    } else {
        run()
    };
    if let Err(error) = result {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
