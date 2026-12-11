//! GPL-3.0-only. Actual provider/Application F64 capture, fake output only.
use super::*;
use crate::decoder_provider as bridge;
use t::worker::{ChunkConsumer, Provider, ReadStatus, SourceFence};
struct Authority;
impl bridge::Authority for Authority {
    fn validate(&mut self, _: &t::worker::Segment) -> bridge::Result<()> {
        Ok(())
    }
}
struct Capture {
    identity: pcm::Identity,
    spec: pcm::StreamSpec,
    next: u64,
    samples: Vec<f64>,
    storage: Vec<&'static str>,
}
impl ChunkConsumer for Capture {
    fn push(&mut self, input: crate::processing::Input<'_>) -> t::Result<()> {
        assert_eq!(input.identity, self.identity);
        assert_eq!(input.spec, self.spec);
        assert_eq!(input.source_start, self.next);
        assert!(input.frames > 0 && input.frames <= 512);
        macro_rules! copy {
            ($samples:expr,$ty:ty,$kind:expr,$convert:expr) => {{
                let mut data = vec![0 as $ty; input.frames * 2];
                pcm::PcmView::new($samples, input.frames, input.spec.layout)
                    .unwrap()
                    .copy_interleaved(&mut data)
                    .unwrap();
                self.samples.extend(data.into_iter().map($convert));
                if !self.storage.contains(&$kind) {
                    self.storage.push($kind);
                }
            }};
        }
        match input.samples {
            crate::processing::SuppliedSamples::I32(s) => {
                copy!(s, i32, "canonical I32", |x| f64::from(x) / 2147483648.0)
            }
            crate::processing::SuppliedSamples::F32(s) => {
                copy!(s, f32, "borrowed native F32", f64::from)
            }
            crate::processing::SuppliedSamples::F64(s) => {
                copy!(s, f64, "supplied normalized F64", |x| x)
            }
        }
        self.next += input.frames as u64;
        Ok(())
    }
}
fn native_matches(actual: pcm::NativeSample, expected: &serde_json::Value) {
    match actual {
        pcm::NativeSample::F32 => assert_eq!(expected["class_name"], "F32"),
        pcm::NativeSample::F64 => assert_eq!(expected["class_name"], "F64"),
        pcm::NativeSample::Integer(n) => {
            assert_eq!(expected["class_name"], "Integer");
            assert_eq!(
                u64::from(n.container_bits()),
                expected["container_bits"].as_u64().unwrap()
            );
            assert_eq!(
                u64::from(n.valid_bits()),
                expected["valid_bits"].as_u64().unwrap()
            );
            assert_eq!(n.signed(), expected["signed"].as_bool().unwrap());
            if expected.get("alignment").is_some() {
                assert_eq!(
                    format!("{:?}", n.alignment()),
                    expected["alignment"].as_str().unwrap()
                );
            }
        }
    }
}
fn upstream(
    media: &Path,
    entry: &serde_json::Value,
    target: u64,
) -> Result<(Vec<f64>, serde_json::Value), String> {
    let fixture = &entry["fixture"];
    let mut provider =
        bridge::DecoderProvider::with_runtime(Authority, crate::playback::runtime::get());
    let inspection = provider
        .inspect(
            crate::import_source::identify(media).map_err(|e| format!("{e:?}"))?,
            Default::default(),
        )
        .map_err(|e| format!("inspect {e:?}"))?;
    let spec = inspection.spec().ok_or("no admitted spec")?;
    native_matches(spec.native, &fixture["native_expected"]);
    assert_eq!(spec.rate as u64, fixture["rate"].as_u64().unwrap());
    assert_eq!(spec.layout.mask(), 3);
    let mut preferences = policy::Preferences::default();
    if entry["precision_policy"] == "ForceF64" {
        preferences.precision = pcm::PrecisionPolicy::ForceF64;
    }
    let decision = policy::shared_decision(
        policy::EndpointKey {
            id: "headless F64 ingress".into(),
            generation: 9,
        },
        policy::Source {
            rate: spec.rate,
            layout: spec.layout,
            native: spec.native,
        },
        preferences,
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
    if entry["precision_policy"] == "ForceF64"
        || spec.native == pcm::NativeSample::F64
        || matches!(spec.native,pcm::NativeSample::Integer(n) if n.valid_bits()==32)
    {
        assert_eq!(decision.processing_precision, pcm::Precision::F64);
    }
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
        .map_err(|e| format!("register {e:?}"))?;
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
        .map_err(|e| format!("open {e:?}"))?;
    let fence = SourceFence {
        identity: segment.identity,
        decode_generation: segment.decode_generation,
    };
    if target > 0 {
        source
            .seek(fence, target)
            .map_err(|e| format!("seek {e:?}"))?;
    }
    let total = fixture["frames"].as_u64().unwrap();
    let mut sink = Capture {
        identity: segment.identity,
        spec,
        next: target,
        samples: Vec::new(),
        storage: Vec::new(),
    };
    let mut ended = false;
    for _ in 0..total + 8 {
        match source.consume(fence, &mut sink) {
            Ok(ReadStatus::Chunk) => (),
            Ok(ReadStatus::VerifiedEnd { source_end }) => {
                assert_eq!(source_end, total);
                ended = true;
                break;
            }
            Err(e) => {
                let retired = source.retire();
                return Err(format!("consume {e:?}; retire {retired:?}"));
            }
        }
    }
    assert!(ended);
    assert_eq!(sink.next, total);
    assert_eq!(sink.samples.len() as u64, (total - target) * 2);
    assert!(
        matches!(source.consume(fence,&mut sink).unwrap(),ReadStatus::VerifiedEnd{source_end} if source_end==total)
    );
    assert_eq!(source.decode_generation(), 47);
    source.retire().map_err(|e| format!("retire {e:?}"))?;
    drop(source);
    provider.unregister(segment.identity).unwrap();
    Ok((
        sink.samples,
        serde_json::json!({"spec":format!("{spec:?}"),"storage":sink.storage,"frames":total-target,"target":target,"stable_eof":true,"original_source_retired":true,"registry_released":true}),
    ))
}

pub(crate) fn run(args: &[String]) {
    let exe = std::env::current_exe().unwrap();
    let root = exe.parent().unwrap();
    let fixtures = fs::canonicalize(&args[3]).unwrap();
    assert_eq!(fixtures, fs::canonicalize(root.join("fixtures")).unwrap());
    assert_eq!(PathBuf::from(&args[5]), root.join("data/report.json"));
    assert!(!root.join("data").exists() && !root.join("cases").exists());
    unsafe { crate::playback::runtime::initialize() };
    fs::create_dir(root.join("data")).unwrap();
    fs::create_dir(root.join("cases")).unwrap();
    let runtime = crate::playback::runtime::get();
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(fixtures.join("CODEC_MATRIX.json")).unwrap()).unwrap();
    fs::write(root.join("data/runtime.json"), serde_json::to_vec_pretty(&serde_json::json!({"available":runtime.available(),"reason":runtime.unavailable_reason(),"set":runtime.set_id(),"compiled_approval":kouphonic_ffmpeg_host::approved().unwrap(),"loaded":super::f32_startup::loaded_runtime(root),"header_policy":format!("{:?}",runtime.header_gain_policy())})).unwrap()).unwrap();
    assert!(runtime.available());
    let mut rows = Vec::new();
    for entry in manifest["cases"].as_array().unwrap() {
        let name = entry["id"].as_str().unwrap();
        println!("CODEC_RUNTIME {name}");
        let fixture = &entry["fixture"];
        let media = fixtures.join(fixture["media"]["path"].as_str().unwrap());
        assert!(
            kouphonic_ffmpeg_host::hash(&fs::read(&media).unwrap())
                .unwrap()
                .eq_ignore_ascii_case(fixture["media"]["sha256"].as_str().unwrap())
        );
        let (raw, proof) = upstream(&media, entry, 0).unwrap();
        let (suffix, seek) = upstream(&media, entry, 147).unwrap();
        assert_eq!(suffix, raw[294..]);
        let factory = entry["profile"] == "factory";
        let mut eq = if factory {
            c::EqDocument::default()
        } else {
            profile("dense32")
        };
        let profile_id = eq.active_profile_id;
        if !factory {
            eq = eq
                .apply_action(&c::ProfileAction::SetSuppression {
                    profile: profile_id,
                    enabled: true,
                })
                .unwrap();
        }
        if entry["mode"] == "Disabled" {
            eq = eq
                .apply_action(&c::ProfileAction::SetReplayGainMode {
                    profile: profile_id,
                    mode: c::ReplayGainMode::Disabled,
                })
                .unwrap();
        }
        let mut settings = Settings {
            eq,
            volume_percent: 100,
            ..Default::default()
        };
        settings.audio.config.force_f64 = entry["precision_policy"] == "ForceF64";
        let source_frames = fixture["frames"].as_u64().unwrap();
        let frames = entry["output_frames"].as_u64().unwrap_or(source_frames);
        let f = super::start_media_settings_capture(
            &root.join("cases").join(name),
            &media,
            settings,
            output::Mode::Normal,
            Some(((frames + 14880) as usize * 2, 10)),
        );
        let v = super::completed(&f, true);
        let applied = v.eq.applied.as_ref().unwrap();
        assert!(applied.accepted_span.matches(&applied.key));
        let expected_precision = if entry["precision_policy"] == "ForceF64" {
            pcm::Precision::F64
        } else {
            pcm::Precision::F32
        };
        assert_eq!(applied.key.precision, expected_precision);
        assert_eq!(
            applied.key.source.stream.native,
            crate::metadata::technical::Native::F32
        );
        let gain = v.eq.gains.applied().unwrap().facts();
        assert_eq!(
            gain.numerical().requested_db,
            entry["requested_db"].as_f64().unwrap(),
            "{name}: {gain:?}"
        );
        assert_eq!(
            gain.numerical().effective_db,
            entry["effective_db"].as_f64().unwrap(),
            "{name}: {gain:?}"
        );
        if entry["backend"] == "Adts" {
            assert_eq!(
                gain.header(),
                &crate::application::eq::EqHeaderGainStatus::NotOpus
            );
            assert!(gain.selection().selected.is_none());
        } else {
            assert_eq!(
                gain.header(),
                &crate::application::eq::EqHeaderGainStatus::Qualified {
                    q78: entry["header_q78"].as_i64().unwrap() as i16
                }
            );
        }
        let row = {
            let sessions = f.trace.sessions.lock().unwrap();
            let st = sessions[0].lock().unwrap();
            assert!(st.capture_failure.is_none());
            assert_eq!(
                v.playback.as_ref().unwrap().submitted_content_frames,
                frames
            );
            assert_eq!(
                v.playback.as_ref().unwrap().played_position_frames,
                source_frames
            );
            assert_eq!(v.playback.as_ref().unwrap().starvation_frames, 0);
            let mut ordinal = 0;
            for (meta, offset, n) in &st.pre_eq_spans {
                assert_eq!(meta.identity, applied.key.identity);
                assert_eq!(meta.output_span.start + *offset as u64, ordinal);
                ordinal += *n as u64;
            }
            assert_eq!(ordinal, frames);
            assert_eq!(st.starts, 1);
            assert!(st.first_write < st.first_start);
            assert_eq!(st.render_allocations, 0);
            assert_eq!(st.render_requested_bytes, 0);
            let tap = f.root.join(if expected_precision == pcm::Precision::F64 {
                "pre-eq.f64"
            } else {
                "pre-eq.f32"
            });
            if expected_precision == pcm::Precision::F64 {
                assert_eq!(st.pre_eq_f64.len() as u64, frames * 2);
                assert!(st.pre_eq.is_empty());
                write_f64(&tap, &st.pre_eq_f64);
            } else {
                assert_eq!(st.pre_eq.len() as u64, frames * 2);
                assert!(st.pre_eq_f64.is_empty());
                fs::write(
                    &tap,
                    st.pre_eq
                        .iter()
                        .flat_map(|x| x.to_le_bytes())
                        .collect::<Vec<_>>(),
                )
                .unwrap();
            }
            let source = f.root.join("source.f64");
            write_f64(&source, &raw);
            let actual = f.root.join("actual.f32");
            fs::write(
                &actual,
                st.samples[..frames as usize * 2]
                    .iter()
                    .flat_map(|x| x.to_le_bytes())
                    .collect::<Vec<_>>(),
            )
            .unwrap();
            serde_json::json!({"case":name,"frames":frames,"precision":format!("{expected_precision:?}"),"gain":format!("{gain:?}"),"applied":format!("{applied:?}"),"upstream":proof,"seek":seek,"source":source,"tap":tap,"actual":actual,"db":gain.numerical().effective_db,"kind":if factory {"flat"} else {"cuts32"},"render_allocations":st.render_allocations,"pool_charge":st.resources.unwrap().0.prepared_bytes,"native_staging":st.resources.unwrap().1,"played_source_end":v.playback.as_ref().unwrap().played_position_frames,"all_original_owners_joined":true})
        };
        f.finish(false);
        rows.push(row);
        fs::write(
            root.join("data/report.partial.json"),
            serde_json::to_vec_pretty(&rows).unwrap(),
        )
        .unwrap();
    }
    fs::write(
        root.join("data/report.json"),
        serde_json::to_vec_pretty(&serde_json::json!({"cases":rows,"native_audio":false})).unwrap(),
    )
    .unwrap();
}
fn write_f64(path: &Path, values: &[f64]) {
    fs::write(
        path,
        values
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect::<Vec<_>>(),
    )
    .unwrap();
}
