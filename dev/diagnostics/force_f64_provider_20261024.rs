//! GPL-3.0-only. Finite long-fixture native-provenance/PCM/trim/EOF proof; no audio.
use kouphonic::{
    decoder_provider as bridge, import_source, pcm,
    playback::{output_policy as policy, typed_transport as t},
    processing,
};
use std::{
    fs,
    path::{Path, PathBuf},
};
use t::worker::{ChunkConsumer, Provider, ReadStatus, SourceFence};
struct Authority;
impl bridge::Authority for Authority {
    fn validate(&mut self, _: &t::worker::Segment) -> bridge::Result<()> {
        Ok(())
    }
}
struct Sink {
    values: Vec<f64>,
    identity: pcm::Identity,
    spec: pcm::StreamSpec,
    next: u64,
    calls: u64,
    storage: Option<&'static str>,
}
impl ChunkConsumer for Sink {
    fn push(&mut self, i: processing::Input<'_>) -> t::Result<()> {
        assert_eq!(
            (i.identity, i.spec, i.source_start),
            (self.identity, self.spec, self.next)
        );
        assert!(i.frames > 0 && i.frames <= 512);
        macro_rules! copy_native {
            ($samples:expr,$ty:ty,$convert:expr) => {{
                let mut raw = vec![0 as $ty; i.frames * 2];
                pcm::PcmView::new($samples, i.frames, i.spec.layout)
                    .unwrap()
                    .copy_interleaved(&mut raw)
                    .unwrap();
                self.values.extend(raw.into_iter().map($convert));
            }};
        }
        let kind = match i.samples {
            processing::SuppliedSamples::I32(s) => {
                copy_native!(s, i32, |v| f64::from(v) / 2147483648.);
                "canonical-I32-scaled-once"
            }
            processing::SuppliedSamples::F32(s) => {
                copy_native!(s, f32, f64::from);
                "native-F32-widened-once"
            }
            processing::SuppliedSamples::F64(s) => {
                copy_native!(s, f64, |v| v);
                "already-normalized-F64-copied"
            }
        };
        assert!(self.storage.is_none_or(|s| s == kind));
        self.storage = Some(kind);
        self.next += i.frames as u64;
        self.calls += 1;
        Ok(())
    }
}
fn loaded(root: &Path) -> Result<serde_json::Value, String> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
    let approved = kouphonic_ffmpeg_host::approved()?;
    let mut rows = Vec::new();
    for node in &approved.nodes {
        let wide: Vec<_> = node.name.encode_utf16().chain(Some(0)).collect();
        let handle = unsafe { GetModuleHandleW(wide.as_ptr()) };
        if handle.is_null() {
            return Err("Approved module not loaded".into());
        }
        let mut buf = vec![0u16; 32768];
        let n = unsafe { GetModuleFileNameW(handle, buf.as_mut_ptr(), buf.len() as u32) } as usize;
        if n == 0 || n >= buf.len() {
            return Err("Module origin unavailable".into());
        }
        let path = fs::canonicalize(PathBuf::from(std::ffi::OsString::from_wide(&buf[..n])))
            .map_err(|e| e.to_string())?;
        let expected = fs::canonicalize(root.join("native/ffmpeg").join(&node.name))
            .map_err(|e| e.to_string())?;
        if path != expected {
            return Err("Module origin mismatch".into());
        }
        let data = fs::read(&path).map_err(|e| e.to_string())?;
        let sha = kouphonic_ffmpeg_host::hash(&data)?;
        if data.len() as u64 != node.bytes || !sha.eq_ignore_ascii_case(&node.sha256) {
            return Err("Module identity mismatch".into());
        }
        rows.push(
            serde_json::json!({"name":node.name,"path":path,"bytes":data.len(),"sha256":sha}),
        );
    }
    Ok(
        serde_json::json!({"compiled_approval":approved,"loaded":rows,"before_first_media_open":true}),
    )
}
fn run() -> Result<(), String> {
    let a: Vec<_> = std::env::args().collect();
    if a.len() == 2 && a[1] == "--help" {
        println!(
            "--run-force-f64-provider --fixtures <exe-root/fixtures> --output <exe-root/data/report.json>"
        );
        return Ok(());
    }
    if a.len() != 6
        || a[1] != "--run-force-f64-provider"
        || a[2] != "--fixtures"
        || a[4] != "--output"
    {
        return Err("Exact provider operands required; no initialization".into());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let root = exe.parent().unwrap();
    let fixtures = fs::canonicalize(&a[3]).map_err(|e| e.to_string())?;
    if fixtures != fs::canonicalize(root.join("fixtures")).map_err(|e| e.to_string())?
        || PathBuf::from(&a[5]) != root.join("data/report.json")
        || root.join("data").exists()
    {
        return Err("Fresh executable-relative provider root required".into());
    }
    unsafe { kouphonic::playback::runtime::initialize() };
    let runtime = kouphonic::playback::runtime::get();
    if !runtime.available() {
        return Err(runtime.unavailable_reason().into());
    }
    let identity = loaded(root)?;
    let m: serde_json::Value = serde_json::from_slice(
        &fs::read(fixtures.join("manifest.json")).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    if m["schema"] != "force-f64-native-20261024-r1"
        || m["cases"].as_array().is_none_or(|r| r.len() != 3)
    {
        return Err("Finite three-source manifest required".into());
    }
    fs::create_dir(root.join("data")).map_err(|e| e.to_string())?;
    let mut rows = Vec::new();
    for row in m["cases"].as_array().unwrap() {
        let name = row["name"].as_str().unwrap();
        let media = fixtures.join(format!("{}.{}", name, row["extension"].as_str().unwrap()));
        assert!(
            kouphonic_ffmpeg_host::hash(&fs::read(&media).map_err(|e| e.to_string())?)?
                .eq_ignore_ascii_case(row["media_sha256"].as_str().unwrap())
        );
        let raw =
            fs::read(fixtures.join(row["oracle"].as_str().unwrap())).map_err(|e| e.to_string())?;
        assert!(
            kouphonic_ffmpeg_host::hash(&raw)?
                .eq_ignore_ascii_case(row["oracle_sha256"].as_str().unwrap())
        );
        assert_eq!(raw.len() % 8, 0);
        let expected: Vec<_> = raw
            .chunks_exact(8)
            .map(|v| f64::from_le_bytes(v.try_into().unwrap()))
            .collect();
        let mut provider = bridge::DecoderProvider::with_runtime(Authority, runtime.clone());
        let inspection = provider
            .inspect(
                import_source::identify(&media).map_err(|e| e.to_string())?,
                Default::default(),
            )
            .map_err(|e| format!("{e:?}"))?;
        let availability = format!("{:?}", inspection.availability());
        let technical = format!("{:?}", inspection.technical());
        let optional = format!("{:?}", inspection.optional_technical());
        let spec = inspection.spec().ok_or("No admitted source")?;
        assert_eq!(spec.rate as u64, row["source_rate"].as_u64().unwrap());
        assert_eq!(spec.layout.mask(), 3);
        assert_eq!(spec.exact_presentation_total, row["source_frames"].as_u64());
        match spec.native {
            pcm::NativeSample::F32 => assert_eq!(row["native"], "F32"),
            pcm::NativeSample::Integer(n) => {
                assert_eq!(row["native"], "Integer");
                assert!(n.signed());
                assert_eq!(n.container_bits(), 32);
                assert_eq!(
                    u64::from(n.valid_bits()),
                    row["valid_bits"].as_u64().unwrap()
                );
                assert_eq!(format!("{:?}", n.alignment()), "Left")
            }
            _ => panic!("Unexpected native provenance"),
        }
        let decision = policy::shared_decision(
            policy::EndpointKey {
                id: "provider-only-no-device".into(),
                generation: 9,
            },
            policy::Source {
                rate: spec.rate,
                layout: spec.layout,
                native: spec.native,
            },
            policy::Preferences {
                precision: pcm::PrecisionPolicy::ForceF64,
                ..Default::default()
            },
            policy::Tuple::new(
                48000,
                3,
                pcm::Encoding::Float32,
                policy::HeaderForm::Extensible,
            )
            .unwrap()
            .wire(),
        )
        .unwrap();
        assert_eq!(decision.processing_precision, pcm::Precision::F64);
        let segment = provider
            .register(
                inspection,
                bridge::Stamp {
                    source_generation: 11,
                    session: 7,
                    output_epoch: 5,
                    device_generation: 9,
                    settings_revision: 13,
                    track_segment: 17,
                    handoff_ticket: 0,
                    decode_generation: 47,
                    membership_revision: 19,
                    query_revision: 23,
                },
                decision,
            )
            .map_err(|e| format!("{e:?}"))?;
        let (_, _, control) = t::transport(
            &segment.decision,
            t::Fence {
                epoch: 5,
                device: 9,
                session: 7,
                settings: 13,
            },
            128,
            2400,
        )
        .unwrap();
        let mut source = provider
            .open(&segment, control.cancellation(5))
            .map_err(|e| format!("{e:?}"))?;
        let fence = SourceFence {
            identity: segment.identity,
            decode_generation: 47,
        };
        let total = row["source_frames"].as_u64().unwrap();
        let mut sink = Sink {
            values: Vec::with_capacity(expected.len()),
            identity: segment.identity,
            spec,
            next: 0,
            calls: 0,
            storage: None,
        };
        let decoded = (|| -> Result<(), String> {
            let mut done = false;
            for _ in 0..total + 8 {
                match source
                    .consume(fence, &mut sink)
                    .map_err(|e| format!("{e:?}"))?
                {
                    ReadStatus::Chunk => (),
                    ReadStatus::VerifiedEnd { source_end } => {
                        assert_eq!(source_end, total);
                        done = true;
                        break;
                    }
                }
            }
            assert!(done);
            assert_eq!(sink.next, total);
            assert!(
                matches!(source.consume(fence,&mut sink).map_err(|e|format!("{e:?}"))?,ReadStatus::VerifiedEnd{source_end} if source_end==total)
            );
            Ok(())
        })();
        let completion = format!("{:?}", provider.completion(segment.identity));
        let optional_completion = format!("{:?}", provider.optional_completion(segment.identity));
        let retired = source.retire().map_err(|e| format!("{e:?}"));
        drop(source);
        let released = provider
            .unregister(segment.identity)
            .map_err(|e| format!("{e:?}"));
        decoded?;
        retired?;
        released?;
        assert_eq!(sink.values.len(), expected.len());
        assert!(sink.values.iter().all(|x| x.is_finite()));
        let max_abs = sink
            .values
            .iter()
            .zip(&expected)
            .map(|(a, b)| (a - b).abs())
            .fold(0f64, f64::max);
        let exact = sink
            .values
            .iter()
            .zip(&expected)
            .all(|(a, b)| a.to_bits() == b.to_bits());
        if row["native"] == "F32" {
            assert!(max_abs <= 0.00004)
        } else {
            assert!(exact)
        }
        let wanted = if name == "f64-wave32-48" {
            "canonical-I32-scaled-once"
        } else if name == "f64-mp3-vbr441" {
            "native-F32-widened-once"
        } else {
            "already-normalized-F64-copied"
        };
        assert_eq!(sink.storage, Some(wanted));
        let bytes: Vec<_> = sink.values.iter().flat_map(|v| v.to_le_bytes()).collect();
        let capture = root.join("data").join(format!("{name}.provider.f64le"));
        fs::write(&capture, &bytes).map_err(|e| e.to_string())?;
        rows.push(serde_json::json!({"name":name,"availability":availability,"spec":format!("{spec:?}"),"technical":technical,"optional":optional,"completion":completion,"optional_completion":optional_completion,"frames":sink.next,"calls":sink.calls,"storage":sink.storage,"processing_precision":"F64","provider_pcm":capture,"provider_pcm_sha256":kouphonic_ffmpeg_host::hash(&bytes)?,"bytes":bytes.len(),"exact_original_bits":exact,"max_abs":max_abs,"stable_eof":true,"original_source_retired":true,"registry_released":true}));
    }
    fs::write(&a[5],serde_json::to_vec_pretty(&serde_json::json!({"runtime":identity,"cases":rows,"native_audio":false,"application_output":false})).unwrap()).map_err(|e|e.to_string())?;
    println!("Three complete optimized provider PCM/trim/count/EOF proofs; no audio");
    Ok(())
}
fn main() {
    if let Err(e) = run() {
        eprintln!("ForceF64 provider HOLD: {e}");
        std::process::exit(1)
    }
}
