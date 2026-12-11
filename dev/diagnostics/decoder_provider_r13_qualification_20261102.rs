//! GPL-3.0-only. Reviewed R77/R80 ordinary provider continuation proof.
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

#[derive(serde::Deserialize)]
struct Case {
    id: String,
    media: String,
    reference: String,
    channels: usize,
    mask: u32,
    rate: u32,
    frames: u64,
    integer_bits: Option<u8>,
    tolerance: f64,
    anchors: Vec<u64>,
}
struct Sink<'a> {
    case: &'a Case,
    expected: &'a [f64],
    at: u64,
    identity: pcm::Identity,
    force: bool,
    calls: usize,
}
impl ChunkConsumer for Sink<'_> {
    fn push(&mut self, input: processing::Input<'_>) -> transport::Result<()> {
        assert_eq!(input.identity, self.identity);
        assert_eq!(input.source_start, self.at);
        assert_eq!(input.spec.rate, self.case.rate);
        assert_eq!(input.spec.layout.mask(), self.case.mask);
        assert_eq!(input.spec.layout.channels(), self.case.channels);
        assert!(input.frames > 0);
        match self.case.integer_bits {
            Some(bits) => assert!(
                matches!(input.spec.native,pcm::NativeSample::Integer(v) if v.valid_bits()==bits && v.container_bits()==32)
            ),
            None => assert_eq!(input.spec.native, pcm::NativeSample::F32),
        }
        assert_eq!(
            matches!(input.samples, processing::SuppliedSamples::F64(_)),
            self.force
        );
        for f in 0..input.frames {
            for c in 0..self.case.channels {
                let actual = match &input.samples {
                    processing::SuppliedSamples::I32(v) => {
                        f64::from(value(v, f, c, self.case.channels)) / 2147483648.0
                    }
                    processing::SuppliedSamples::F32(v) => {
                        f64::from(value(v, f, c, self.case.channels))
                    }
                    processing::SuppliedSamples::F64(v) => value(v, f, c, self.case.channels),
                };
                let wanted = self.expected[(self.at as usize + f) * self.case.channels + c];
                assert!(actual.is_finite());
                if self.case.tolerance == 0.0 {
                    assert_eq!(
                        actual,
                        wanted,
                        "{} frame{} channel{}",
                        self.case.id,
                        self.at + f as u64,
                        c
                    );
                } else {
                    assert!(
                        (actual - wanted).abs() <= self.case.tolerance,
                        "{} frame{} channel{} actual{} expected{}",
                        self.case.id,
                        self.at + f as u64,
                        c,
                        actual,
                        wanted
                    );
                }
            }
        }
        self.at += input.frames as u64;
        self.calls += 1;
        Ok(())
    }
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
struct Reject {
    attempts: usize,
}
impl ChunkConsumer for Reject {
    fn push(&mut self, input: processing::Input<'_>) -> transport::Result<()> {
        assert!(input.frames > 0);
        self.attempts += 1;
        Err(transport::Error::Capacity)
    }
}
fn fault_leg(
    runtime: &Arc<bridge::OptionalRuntime>,
    root: &Path,
    case: &Case,
    force: bool,
    serial: u64,
    mode: u8,
) -> serde_json::Value {
    let allowed = Arc::new(AtomicBool::new(true));
    let mut provider =
        bridge::DecoderProvider::with_runtime(Authority(allowed.clone()), Arc::clone(runtime));
    let path = root.join(&case.media);
    let inspected = provider
        .inspect(import_source::identify(&path).unwrap(), Default::default())
        .unwrap();
    let spec = inspected.spec().unwrap();
    let segment = provider
        .register(inspected, stamp(serial), decision(spec, force))
        .unwrap();
    let ctrl = control(&segment);
    let mut source = provider
        .open(&segment, ctrl.cancellation(segment.identity.output_epoch))
        .unwrap();
    let original_generation = source.decode_generation();
    let bytes = fs::read(root.join(&case.reference)).unwrap();
    let expected: Vec<f64> = bytes
        .chunks_exact(4)
        .map(|b| {
            let w = u32::from_le_bytes(b.try_into().unwrap());
            if case.integer_bits.is_some() {
                f64::from(w as i32) / 2147483648.0
            } else {
                f64::from(f32::from_bits(w))
            }
        })
        .collect();
    let mut sink = Sink {
        case,
        expected: &expected,
        at: 0,
        identity: segment.identity,
        force,
        calls: 0,
    };
    if matches!(mode, 1 | 3) {
        assert!(matches!(
            source.consume(fence(&segment), &mut sink),
            Ok(ReadStatus::Chunk)
        ));
        assert!(sink.calls > 0 && sink.at < case.frames);
    }
    let before = (sink.at, sink.calls);
    let mut rejected_attempts = 0;
    if mode == 6 {
        let mut stale = fence(&segment);
        stale.decode_generation += 1;
        assert!(matches!(
            source.consume(stale, &mut sink),
            Err(ReadFailure::Source(transport::SourceFault::SourceChanged))
        ));
        assert_eq!((sink.at, sink.calls), before);
        assert!(provider.diagnostic(segment.identity).is_none());
        assert!(matches!(
            source.consume(fence(&segment), &mut sink),
            Ok(ReadStatus::Chunk)
        ));
        assert!(sink.at > 0);
        assert!(provider.diagnostic(segment.identity).is_none());
    } else {
        match mode {
            0 | 1 => {
                allowed.store(false, Ordering::Release);
            }
            2 | 3 => {
                ctrl.request(segment.identity.output_epoch + 1).unwrap();
            }
            4 => {
                let mut reject = Reject { attempts: 0 };
                assert_eq!(
                    source.consume(fence(&segment), &mut reject),
                    Err(ReadFailure::Consumer(transport::Error::Capacity))
                );
                assert_eq!(reject.attempts, 1);
                rejected_attempts = reject.attempts;
            }
            5 => {
                assert!(source.seek(fence(&segment), case.frames + 1).is_err());
            }
            _ => unreachable!(),
        }
        assert!(matches!(
            source.consume(fence(&segment), &mut sink),
            Err(ReadFailure::Source(_))
        ));
        assert_eq!((sink.at, sink.calls), before);
        let first = provider
            .diagnostic(segment.identity)
            .expect("Original failure diagnostic");
        if mode < 4 {
            assert_eq!(
                first.cause,
                if mode < 2 {
                    bridge::Cause::Stale
                } else {
                    bridge::Cause::Canceled
                }
            );
        }
        if mode == 4 {
            assert_eq!(first.cause, bridge::Cause::Consumer);
        }
        assert!(matches!(
            source.consume(fence(&segment), &mut sink),
            Err(ReadFailure::Source(_))
        ));
        assert_eq!((sink.at, sink.calls), before);
        assert_eq!(provider.diagnostic(segment.identity), Some(first));
    }
    assert_eq!(source.decode_generation(), original_generation);
    assert!(provider.completion(segment.identity).is_none());
    assert!(fs::OpenOptions::new().write(true).open(&path).is_err());
    source.retire().unwrap();
    drop(source);
    provider.unregister(segment.identity).unwrap();
    assert!(bridge::optional_native_resource_accounting()["active"].is_null());
    drop(fs::OpenOptions::new().write(true).open(&path).unwrap());
    serde_json::json!({"id":case.id,"force_f64":force,"mode":mode,"prior_frames":before.0,"consumer_rejection_attempts":rejected_attempts,"no_later_consumer_publication":mode!=6,"original_native_and_source_retirement":true,"passed":true})
}
fn run() -> Result<(), String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() != 3 || args[0] != "--verify-r13" {
        return Err("Expected --verify-r13 <workspace> <matrix>".into());
    }
    let root = PathBuf::from(&args[1]);
    let matrix = fs::read(&args[2]).map_err(|e| e.to_string())?;
    let cases: Vec<Case> = serde_json::from_slice(&matrix).map_err(|e| e.to_string())?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let data = exe.parent().unwrap().join("data");
    if data.exists() {
        return Err("Fresh diagnostic data owner required".into());
    }
    fs::create_dir(&data).map_err(|e| e.to_string())?;
    unsafe { kouphonic::playback::runtime::initialize() };
    let runtime = kouphonic::playback::runtime::get();
    assert!(runtime.available(), "{:?}", runtime.unavailable_reason());
    assert_eq!(
        runtime.set_id(),
        "playback-generalization-20261102-successor-r13"
    );
    assert_eq!(
        runtime.header_gain_policy().unwrap().policy_revision.get(),
        18
    );
    let mut report = serde_json::json!({"passed":false,"set_id":runtime.set_id(),"policy":18,"matrix_sha256":kouphonic_ffmpeg_host::hash(&matrix)?,"rows":[],"configurations":cases.len(),"audio_endpoint_opened":false,"native_allocation_total_complete":false,"loaded_nodes":loaded(exe.parent().unwrap()),"fault_rows":[]});
    fs::write(
        data.join("report.json"),
        serde_json::to_vec_pretty(&report).unwrap(),
    )
    .unwrap();
    let mut serial = 0;
    for case in &cases {
        let bytes = fs::read(root.join(&case.reference)).map_err(|e| e.to_string())?;
        assert_eq!(bytes.len(), case.frames as usize * case.channels * 4);
        let expected: Vec<f64> = bytes
            .chunks_exact(4)
            .map(|b| {
                let word = u32::from_le_bytes(b.try_into().unwrap());
                if case.integer_bits.is_some() {
                    f64::from(word as i32) / 2147483648.0
                } else {
                    f64::from(f32::from_bits(word))
                }
            })
            .collect();
        for force in [false, true] {
            for target in &case.anchors {
                serial += 1;
                let active = Arc::new(AtomicBool::new(true));
                let mut provider =
                    bridge::DecoderProvider::with_runtime(Authority(active), Arc::clone(&runtime));
                let inspected = provider
                    .inspect(
                        import_source::identify(&root.join(&case.media)).unwrap(),
                        Default::default(),
                    )
                    .unwrap();
                let facts = inspected
                    .optional_technical()
                    .expect("Actual native inspection facts");
                assert_eq!(facts.rate, case.rate);
                assert_eq!(facts.mask, case.mask);
                assert_eq!(facts.exact_total, Some(case.frames));
                assert!(facts.trim_known);
                let spec = inspected.spec().expect("Admitted native source descriptor");
                assert_eq!(spec.rate, case.rate);
                assert_eq!(spec.layout.mask(), case.mask);

                let segment = provider
                    .register(inspected, stamp(serial), decision(spec, force))
                    .unwrap();
                let ctrl = control(&segment);
                let cancel = ctrl.cancellation(segment.identity.output_epoch);
                let mut source = provider.open(&segment, cancel).unwrap();
                assert!(
                    fs::OpenOptions::new()
                        .write(true)
                        .open(root.join(&case.media))
                        .is_err()
                );
                source.seek(fence(&segment), *target).unwrap();
                let mut sink = Sink {
                    case,
                    expected: &expected,
                    at: *target,
                    identity: segment.identity,
                    force,
                    calls: 0,
                };
                loop {
                    match source.consume(fence(&segment), &mut sink).unwrap() {
                        ReadStatus::Chunk => (),
                        ReadStatus::VerifiedEnd { source_end } => {
                            assert_eq!(source_end, case.frames);
                            break;
                        }
                    }
                }
                assert_eq!(sink.at, case.frames);
                assert_eq!(sink.calls == 0, *target == case.frames);
                source.retire().unwrap();
                drop(source);
                provider.unregister(segment.identity).unwrap();
                drop(
                    fs::OpenOptions::new()
                        .write(true)
                        .open(root.join(&case.media))
                        .unwrap(),
                );
                report["rows"].as_array_mut().unwrap().push(serde_json::json!({"id":case.id,"force_f64":force,"anchor":target,"frames":case.frames,"passed":true}));
                fs::write(
                    data.join("report.json"),
                    serde_json::to_vec_pretty(&report).unwrap(),
                )
                .unwrap();
            }
        }
    }
    let carriers = [
        cases
            .iter()
            .filter(|c| c.integer_bits.is_some())
            .max_by_key(|c| c.frames)
            .unwrap(),
        cases
            .iter()
            .filter(|c| c.integer_bits.is_none() && c.channels == 8)
            .max_by_key(|c| c.frames)
            .unwrap(),
        cases
            .iter()
            .filter(|c| c.id.starts_with("origin-"))
            .max_by_key(|c| c.frames)
            .unwrap(),
    ];
    for case in carriers {
        for force in [false, true] {
            for mode in 0..7 {
                serial += 1;
                let row = fault_leg(&runtime, &root, case, force, serial, mode);
                report["fault_rows"].as_array_mut().unwrap().push(row);
                fs::write(
                    data.join("report.json"),
                    serde_json::to_vec_pretty(&report).unwrap(),
                )
                .unwrap();
            }
        }
    }
    report["passed"] = true.into();
    fs::write(
        data.join("report.json"),
        serde_json::to_vec_pretty(&report).unwrap(),
    )
    .unwrap();
    println!(
        "R13_PROVIDER configurations={} legs={} original_retirement=true no_endpoint=true",
        cases.len(),
        serial
    );
    Ok(())
}
fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1)
    }
}
