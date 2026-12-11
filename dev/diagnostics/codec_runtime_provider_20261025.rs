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
fn metadata_join(
    media: &Path,
    name: &str,
    row: &serde_json::Value,
    f: bridge::OptionalFacts,
    header: Option<&kouphonic::eq_contract::HeaderGainFacts>,
    policy: Option<kouphonic::eq_contract::RuntimePolicyIdentity>,
) -> Result<serde_json::Value, String> {
    use kouphonic::{
        eq_contract as c,
        metadata::{loudness, technical as m},
    };
    let source = import_source::identify(media).map_err(|e| e.to_string())?;
    let stream = if name.starts_with("opus-") {
        let h = header.ok_or("No actual initialized header")?;
        assert_eq!(h.output_gain_q78, 1536);
        assert_eq!(h.application, c::HeaderApplication::AppliedOnce);
        h.source.stream.clone()
    } else {
        assert!(header.is_none() && !f.trim_known && f.exact_total.is_none());
        m::Stream {
            backend: m::Backend::OptionalFfmpeg,
            container: m::Container::Adts,
            codec: m::Codec::AacLc,
            profile: f.profile,
            stream_id: f.stream_index,
            stream_index: f.stream_index,
            stream_count: f.stream_count,
            default_audio_count: f.default_audio_count,
            sample_rate: f.rate,
            channel_mask: f.mask,
            native: m::Native::F32,
            total_kind: m::TotalKind::Unknown,
            total_frames: None,
            trim: m::Trim::Unavailable,
            timebase_num: f.timebase.numerator(),
            timebase_den: f.timebase.denominator(),
            capability_revision: 1,
            spec_revision: 1,
        }
    };
    let facts = m::Facts::new(&source, stream).map_err(|e| e.to_string())?;
    let read = loudness::read_source(&source, &facts, &std::sync::atomic::AtomicBool::new(false));
    if name == "adts-src441" {
        assert!(matches!(read, c::DomainRead::Partial(_)));
        return Ok(
            serde_json::json!({"parsed":format!("{read:?}"),"trim_unavailable":true,"loudness_unavailable":true,"actual_source_facts":facts}),
        );
    }
    let c::DomainRead::Complete(snapshot) = read else {
        return Err("Long Opus loudness parse incomplete".into());
    };
    let header = header.unwrap();
    let policy = policy.ok_or("No policy")?;
    assert!(header.qualifies(&snapshot.source, policy, 1536));
    let captured = c::CapturedLoudness {
        track: kouphonic::query::TrackId::new(1).unwrap(),
        source: snapshot.source.clone(),
        metadata_revision: std::num::NonZeroU64::new(1),
        availability: c::LoudnessAvailability::Available,
        snapshot: Some(snapshot),
    };
    let mut profile = c::EqDocument::default().profiles.as_slice()[0].clone();
    profile.preamp_without_db = c::PreampDb::new(-6.).unwrap();
    if row["mode"] == "Disabled" {
        profile.rg_mode = c::ReplayGainMode::Disabled;
    }
    let gain = loudness::resolve_gain(&profile, &captured, Some(header), Some(policy));
    if row["mode"] == "Disabled" {
        assert_eq!(gain.availability, c::GainAvailability::Disabled);
        assert!(gain.selected.is_none());
        assert_eq!(gain.requested_db, -6.);
    } else {
        let selected = gain.selected.ok_or("Long source R128 missing")?;
        assert_eq!(selected.scheme, c::GainScheme::R128);
        assert_eq!(selected.scope, c::GainScope::Track);
        assert_eq!(selected.raw_db, -10.);
        assert_eq!(selected.target_correction_db, 5.);
        assert_eq!(gain.requested_db, -5.);
        assert!(selected.matching_peak.is_none());
    }
    Ok(
        serde_json::json!({"parsed":format!("{:?}",captured.snapshot),"gain":format!("{gain:?}"),"actual_prepared_header":format!("{header:?}"),"runtime_policy_revision":policy.policy_revision,"header_applied_once":true}),
    )
}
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
            "--run-codec-runtime-provider --fixtures <exe-root/fixtures> --output <exe-root/data/report.json>"
        );
        return Ok(());
    }
    if a.len() != 6
        || a[1] != "--run-codec-runtime-provider"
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
    if m["schema"] != "codec-runtime-native-20261025-r1"
        || m["cases"].as_array().is_none_or(|r| r.len() != 3)
    {
        return Err("Finite three-source manifest required".into());
    }
    fs::create_dir(root.join("data")).map_err(|e| e.to_string())?;
    let mut rows = Vec::new();
    for row in m["cases"].as_array().unwrap() {
        let name = row["name"].as_str().unwrap();
        let media = fixtures.join(row["media"].as_str().ok_or("Missing media")?);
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
        let optional_facts = inspection
            .optional_technical()
            .ok_or("Missing actual optional facts")?;
        let optional = format!("{:?}", optional_facts);
        let spec = inspection.spec().ok_or("No admitted source")?;
        assert_eq!(spec.rate as u64, row["source_rate"].as_u64().unwrap());
        assert_eq!(spec.layout.mask(), 3);
        if row["name"] == "adts-src441" {
            assert!(spec.exact_presentation_total.is_none());
        } else {
            assert!(
                spec.exact_presentation_total
                    .is_none_or(|n| Some(n) == row["source_frames"].as_u64())
            );
        }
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
        let metadata_proof = metadata_join(
            &media,
            name,
            row,
            optional_facts,
            provider
                .header_gain_facts(&segment)
                .map_err(|e| format!("{e:?}"))?
                .as_ref(),
            runtime.header_gain_policy(),
        )?;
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
            assert!(
                exact,
                "Full selected-runtime Float32 oracle widened exactly"
            )
        } else {
            assert!(exact)
        }
        // The optional adapter widens its real native F32 when F64 is requested;
        // Pipeline receives normalized F64 and copies it without new precision.
        assert_eq!(sink.storage, Some("already-normalized-F64-copied"));
        let bytes: Vec<_> = sink.values.iter().flat_map(|v| v.to_le_bytes()).collect();
        let capture = root.join("data").join(format!("{name}.provider.f64le"));
        fs::write(&capture, &bytes).map_err(|e| e.to_string())?;
        rows.push(serde_json::json!({"name":name,"metadata_proof":metadata_proof,"availability":availability,"spec":format!("{spec:?}"),"technical":technical,"optional":optional,"completion":completion,"optional_completion":optional_completion,"frames":sink.next,"calls":sink.calls,"storage":sink.storage,"processing_precision":"F64","provider_pcm":capture,"provider_pcm_sha256":kouphonic_ffmpeg_host::hash(&bytes)?,"bytes":bytes.len(),"exact_original_bits":exact,"max_abs":max_abs,"stable_eof":true,"original_source_retired":true,"registry_released":true}));
    }
    fs::write(&a[5],serde_json::to_vec_pretty(&serde_json::json!({"runtime":identity,"cases":rows,"native_audio":false,"application_output":false})).unwrap()).map_err(|e|e.to_string())?;
    println!(
        "Three complete combined optimized provider PCM/metadata/trim/count/EOF proofs; no audio"
    );
    Ok(())
}
fn main() {
    if let Err(e) = run() {
        eprintln!("ForceF64 provider HOLD: {e}");
        std::process::exit(1)
    }
}
