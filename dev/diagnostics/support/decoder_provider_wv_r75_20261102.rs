// GPL-3.0-only. Original-host R75 provider precision/count/lifetime controls.
use super::*;
use std::io::Write;
const CASES: &str = include_str!("decoder_provider_wv_r75_matrix_20261102.json");
struct Checked {
    words: Arc<Vec<u32>>,
    at: u64,
    channels: usize,
    float: bool,
    force: bool,
    identity: pcm::Identity,
    pushes: usize,
}
impl ChunkConsumer for Checked {
    fn push(&mut self, input: processing::Input<'_>) -> transport::Result<()> {
        assert_eq!(
            (input.identity, input.source_start),
            (self.identity, self.at)
        );
        assert!(input.frames > 0 && input.frames <= 512);
        assert_eq!(input.spec.layout.channels(), self.channels);
        for n in 0..input.frames {
            for c in 0..self.channels {
                let bits = self.words[(self.at as usize + n) * self.channels + c];
                match &input.samples {
                    processing::SuppliedSamples::I32(v) => {
                        assert!(!self.float && !self.force);
                        assert_eq!(value(v, n, c, self.channels) as u32, bits);
                    }
                    processing::SuppliedSamples::F32(v) => {
                        assert!(self.float && !self.force);
                        assert_eq!(value(v, n, c, self.channels).to_bits(), bits);
                    }
                    processing::SuppliedSamples::F64(v) => {
                        assert!(self.force);
                        let expected = if self.float {
                            f64::from(f32::from_bits(bits))
                        } else {
                            f64::from(bits as i32) / 2147483648.0
                        };
                        assert_eq!(value(v, n, c, self.channels).to_bits(), expected.to_bits());
                    }
                }
            }
        }
        self.at += input.frames as u64;
        self.pushes += 1;
        Ok(())
    }
}
fn selected(spec: pcm::StreamSpec, force: bool) -> policy::Decision {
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
            } else if spec.native == pcm::NativeSample::F32 {
                pcm::Encoding::Float32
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
fn exercise(
    runtime: Arc<bridge::OptionalRuntime>,
    path: &Path,
    words: Arc<Vec<u32>>,
    case: &serde_json::Value,
    target: u64,
    force: bool,
    generation: u64,
    mode: u8,
) -> serde_json::Value {
    let allowed = Arc::new(AtomicBool::new(true));
    let mut provider =
        bridge::DecoderProvider::with_runtime(Authority(allowed.clone()), runtime.clone());
    let inspected = provider
        .inspect(import_source::identify(path).unwrap(), Default::default())
        .unwrap();
    let facts = inspected.optional_technical().unwrap();
    let frames = case["frames"].as_u64().unwrap();
    let channels = case["channels"].as_u64().unwrap() as usize;
    let float = case["kind"] == "f";
    assert_eq!(
        (facts.codec, facts.rate as u64, facts.mask as u64),
        (
            4,
            case["rate"].as_u64().unwrap(),
            case["mask"].as_u64().unwrap()
        )
    );
    assert_eq!(
        facts.exact_total,
        if case["original_total_known"] == true {
            Some(frames)
        } else {
            None
        }
    );
    assert!(facts.trim_known);
    assert!(inspected.header_gain_facts().is_none());
    if float {
        assert_eq!(facts.native, pcm::NativeSample::F32);
        assert!(!facts.lossless_integer());
    } else {
        let pcm::NativeSample::Integer(integer) = facts.native else {
            panic!("Original integer required")
        };
        assert_eq!(
            u64::from(integer.valid_bits()),
            case["valid_bits"].as_u64().unwrap()
        );
        assert!(facts.lossless_integer());
    }
    let spec = inspected.spec().unwrap();
    let segment = provider
        .register(inspected, stamp(generation), selected(spec, force))
        .unwrap();
    let cancel = control(&segment);
    let mut source = provider
        .open(&segment, cancel.cancellation(segment.identity.output_epoch))
        .unwrap();
    assert!(fs::OpenOptions::new().write(true).open(path).is_err());
    let mut sink = Checked {
        words,
        at: 0,
        channels,
        float,
        force,
        identity: segment.identity,
        pushes: 0,
    };
    // Worker seeks a freshly opened source to its feed anchor before consume.
    // Post-consume native-frame reconstruction is covered by the separate
    // actual-adapter R75 controls and original-host reservation controls.
    let mut serial = None;
    let before = (sink.at, sink.pushes);
    if target > frames {
        assert!(source.seek(fence(&segment), target).is_err());
        assert!(matches!(
            source.consume(fence(&segment), &mut sink),
            Err(ReadFailure::Source(_))
        ));
        assert_eq!((sink.at, sink.pushes), before);
        assert!(provider.optional_completion(segment.identity).is_none());
    } else {
        source.seek(fence(&segment), target).unwrap();
        sink.at = target;
        let reserved = bridge::optional_native_resource_accounting();
        let active = &reserved["active"];
        serial = Some(active["serial"].clone());
        assert!(serial.as_ref().unwrap().as_u64().unwrap() > 0);
        assert_eq!(active["native_rust_original_session_backing_bytes"], 1344);
        assert_eq!(
            active["native_rust_current_and_origin_residual_io_peak_bytes"],
            1856
        );
        let parts = &active["guarded_wavpack_full_frame_envelope"];
        assert_eq!(parts["native_samples_bound"], 150000);
        assert_eq!(parts["one_full_frame_pool_unit_requested"], 10805008);
        assert_eq!(parts["origin_reserved"], true);
        assert_eq!(parts["frame_context_packet_controls_phase_upper"], 22842856);
        let mut settled = false;
        let mut armed = false;
        for _ in 0..10000 {
            match source.consume(fence(&segment), &mut sink) {
                Ok(ReadStatus::Chunk) => {
                    if mode != 0 && !armed {
                        armed = true;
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
                        let error = provider.diagnostic(segment.identity).unwrap();
                        assert_eq!(
                            error.cause,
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
                        assert_eq!(provider.diagnostic(segment.identity), Some(error));
                        assert_eq!((sink.at, sink.pushes), before);
                        settled = true;
                        break;
                    }
                }
                Ok(ReadStatus::VerifiedEnd { source_end }) => {
                    assert_eq!((source_end, sink.at), (frames, frames));
                    let end = provider.optional_completion(segment.identity).unwrap();
                    assert_eq!(end.observed_presentation_frames, frames);
                    assert!(end.trim_known);
                    settled = true;
                    break;
                }
                Err(e) => panic!("Actual WV provider {e:?}"),
            }
        }
        assert!(settled);
        if mode != 0 {
            assert!(armed);
        }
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
    serde_json::json!({"name":case["name"],"force_f64":force,"target":target,"mode":mode,"source_frames_reached":sink.at,"consumer_calls":sink.pushes,"original_total_known":case["original_total_known"],"native_scalar":case["kind"],"native150000_geometry":true,"all_seek_reconstruction_reserved":true,"exact_original_bits_or_normalization":true,"original_file_and_slot_returned":true,"passed":true})
}
pub(super) fn run() -> Result<(), String> {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    if args.len() != 2 || args[0] != "--verify-wv-r75" {
        return Err("Expected --verify-wv-r75 <workspace-root>".into());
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
    fs::create_dir(&inputs).map_err(|e| e.to_string())?;
    unsafe { kouphonic::playback::runtime::initialize() };
    let runtime = kouphonic::playback::runtime::get();
    let mut report = serde_json::json!({"passed":false,"suite":"R75_WV_ordinary_provider","rows":[],"input_configs":[],"policy":runtime.header_gain_policy().map(|p|p.policy_revision.get()),"set_id":runtime.set_id(),"matrix_sha256":kouphonic_ffmpeg_host::hash(CASES.as_bytes())?,"endpoint_opened":false,"native_allocation_total_complete":false});
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        assert!(runtime.available(), "{}", runtime.unavailable_reason());
        assert_eq!(
            runtime.set_id(),
            "playback-generalization-20261102-successor-r12"
        );
        assert_eq!(
            runtime.header_gain_policy().unwrap().policy_revision.get(),
            17
        );
        assert_eq!(runtime.production_mask(), 31);
        report["loaded_modules"] = loaded(root);
        let matrix: serde_json::Value = serde_json::from_str(CASES).unwrap();
        let cases = matrix["cases"].as_array().unwrap();
        assert_eq!(cases.len(), 74);
        let mut generation = 2000;
        for case in cases {
            let audio = admitted(&workspace, &case["media"]);
            let oracle = admitted(&workspace, &case["oracle"]);
            assert_eq!(
                oracle.len(),
                case["frames"].as_u64().unwrap() as usize
                    * case["channels"].as_u64().unwrap() as usize
                    * 4
            );
            let words = Arc::new(
                oracle
                    .chunks_exact(4)
                    .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
                    .collect::<Vec<_>>(),
            );
            let path = inputs.join(format!("{}.wv", case["name"].as_str().unwrap()));
            let mut output = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .unwrap();
            output.write_all(&audio).unwrap();
            output.sync_all().unwrap();
            drop(output);
            report["input_configs"]
                .as_array_mut()
                .unwrap()
                .push(case.clone());
            let frames = case["frames"].as_u64().unwrap();
            let targets = std::collections::BTreeSet::from([
                0,
                1,
                frames / 2,
                frames.saturating_sub(1),
                frames,
                frames + 1,
            ]);
            for force in [false, true] {
                for target in &targets {
                    generation += 1;
                    report["rows"].as_array_mut().unwrap().push(exercise(
                        runtime.clone(),
                        &path,
                        words.clone(),
                        case,
                        *target,
                        force,
                        generation,
                        0,
                    ));
                }
                for mode in [1, 2] {
                    generation += 1;
                    report["rows"].as_array_mut().unwrap().push(exercise(
                        runtime.clone(),
                        &path,
                        words.clone(),
                        case,
                        0,
                        force,
                        generation,
                        mode,
                    ));
                }
            }
        }
        assert_eq!(report["rows"].as_array().unwrap().len(), 1184);
        assert!(bridge::optional_native_resource_accounting()["active"].is_null());
    }));
    if outcome.is_ok() {
        report["passed"] = true.into();
    } else {
        report["failure"] =
            "R75 ordinary-provider assertion failed; exact first failure preserved in run log"
                .into();
    }
    fs::write(
        data.join("report.json"),
        serde_json::to_vec_pretty(&report).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    if report["passed"] != true {
        return Err(report["failure"].to_string());
    }
    println!("R75 ordinary provider1184rows/74original-total configurations passed; no endpoint");
    Ok(())
}
