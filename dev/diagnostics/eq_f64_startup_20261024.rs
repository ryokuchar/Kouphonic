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
fn terminal(f: &Case) -> ApplicationSnapshot {
    f.view(|v| {
        v.playback.as_ref().is_some_and(|p| {
            p.worker_completed
                && (p.state == DeviceState::Ended
                    || p.failure.is_some()
                    || p.teardown_failure.is_some())
        })
    })
}
fn settings(entry: &serde_json::Value) -> Settings {
    let mut eq = if entry["profile"] == "factory" {
        c::EqDocument::default()
    } else {
        profile("dense32")
    };
    let id = eq.active_profile_id;
    if entry["profile"] != "factory" {
        eq = eq
            .apply_action(&c::ProfileAction::SetSuppression {
                profile: id,
                enabled: true,
            })
            .unwrap();
    }
    if entry["mode"] == "Disabled" {
        eq = eq
            .apply_action(&c::ProfileAction::SetReplayGainMode {
                profile: id,
                mode: c::ReplayGainMode::Disabled,
            })
            .unwrap();
    }
    let mut s = Settings {
        eq,
        volume_percent: 100,
        ..Default::default()
    };
    s.audio.config.force_f64 = entry["precision_policy"] == "ForceF64";
    s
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
struct ControlRows {
    rows: Vec<serde_json::Value>,
    path: PathBuf,
}
impl ControlRows {
    fn push(&mut self, row: serde_json::Value) {
        self.rows.push(row);
        fs::write(&self.path, serde_json::to_vec_pretty(&self.rows).unwrap()).unwrap();
    }
}
fn controls(
    root: &Path,
    entries: &[serde_json::Value],
    fixture_root: &Path,
    skip_first_nine: bool,
    numerical_only: bool,
) -> Vec<serde_json::Value> {
    let mut rows = ControlRows {
        rows: Vec::new(),
        path: root.parent().unwrap().join("data/controls.partial.json"),
    };
    for id in ["signed32-wave48-force", "signed32-aiff441-force"] {
        let entry = entries.iter().find(|e| e["id"] == id).unwrap();
        let media = Path::new(entry["fixture"]["media"]["path"].as_str().unwrap());
        for mode in [
            output::Mode::Endpoint,
            output::Mode::Period,
            output::Mode::Buffer,
            output::Mode::Encoding,
            output::Mode::WriteFail,
            output::Mode::StartFail,
            output::Mode::CloseFail,
        ] {
            if numerical_only || (skip_first_nine && id == "signed32-wave48-force") {
                continue;
            }
            let name = format!("control-{id}-{mode:?}");
            let f = super::start_media_settings_capture(
                &root.join(&name),
                media,
                settings(entry),
                mode,
                Some((65536, 10)),
            );
            let v = terminal(&f);
            let p = v.playback.as_ref().unwrap();
            assert!(p.failure.is_some() || p.teardown_failure.is_some());
            let written = matches!(mode, output::Mode::StartFail | output::Mode::CloseFail);
            assert_eq!(v.eq.applied.is_some(), written);
            if !written {
                for st in f.trace.sessions.lock().unwrap().iter() {
                    let s = st.lock().unwrap();
                    assert_eq!((s.submitted, s.starts), (0, 0));
                }
            }
            let row = serde_json::json!({"case":name,"applied":written,"failure":format!("{:?}",p.failure),"teardown":format!("{:?}",p.teardown_failure),"original_join":true});
            f.finish(mode == output::Mode::CloseFail);
            rows.push(row);
        }
        for close in [false, true] {
            if numerical_only || (skip_first_nine && id == "signed32-wave48-force") {
                continue;
            }
            let name = format!("control-{id}-cancel-{close}");
            let f = super::start_media_settings_capture(
                &root.join(&name),
                media,
                settings(entry),
                output::Mode::BarrierHold,
                Some((65536, 10)),
            );
            wait("F64 preStart barrier", || {
                f.trace.barrier_seen.load(Ordering::Acquire).then_some(())
            });
            assert!(f.view(|_| true).eq.applied.is_none());
            if close {
                f.app.as_ref().unwrap().request_close();
            } else {
                f.command(|| Command::Stop);
                f.view(|v| {
                    v.playback
                        .as_ref()
                        .is_some_and(|p| p.worker_completed && p.output_stop_acknowledged)
                });
            }
            for st in f.trace.sessions.lock().unwrap().iter() {
                let s = st.lock().unwrap();
                assert_eq!((s.submitted, s.starts), (0, 0));
            }
            f.finish(false);
            rows.push(
                serde_json::json!({"case":name,"no_write_start_applied":true,"original_join":true}),
            );
        }
        let name = format!("control-{id}-unsafe-bank");
        let mut setup = settings(entry);
        setup.eq = profile("unsafe32");
        // Compensated32 positive sections can be valid in F64. The refusal
        // control explicitly removes compensation, preserving its unsafe bound.
        setup.eq = setup
            .eq
            .apply_action(&c::ProfileAction::SetSuppression {
                profile: setup.eq.active_profile_id,
                enabled: false,
            })
            .unwrap();
        let f = super::start_media_settings_capture(
            &root.join(&name),
            media,
            setup,
            output::Mode::Normal,
            Some((65536, 10)),
        );
        let v = terminal(&f);
        fs::write(f.root.join("numerical-snapshot.txt"), format!("{v:#?}")).unwrap();
        assert_eq!(
            v.playback.as_ref().unwrap().failure,
            Some(DeviceFailure::Transport)
        );
        assert!(!v.eq.saved.active_profile().unwrap().suppress_boosts);
        assert!(v.eq.applied.is_none());
        for st in f.trace.sessions.lock().unwrap().iter() {
            let s = st.lock().unwrap();
            assert_eq!((s.submitted, s.starts), (0, 0));
            assert_eq!(
                s.render_error,
                Some(t::Error::Dsp(p::DspError::UnsafeFilterEnvelope))
            );
            assert!(s.samples.is_empty());
        }
        f.finish(false);
        rows.push(serde_json::json!({"case":name,"no_write_start_applied":true,"original_join":true,"numerical_rejection_exact":"Dsp(UnsafeFilterEnvelope)","device_failure":"Transport","uncompensated":true}));
    }
    if numerical_only {
        return rows.rows;
    }
    let entry = entries
        .iter()
        .find(|e| e["id"] == "signed32-aiff441-force")
        .unwrap();
    let media = Path::new(entry["fixture"]["media"]["path"].as_str().unwrap());
    let name = "f64-aiff-deferred-resume-seek";
    let f = super::start_media_settings_capture(
        &root.join(name),
        media,
        settings(entry),
        output::Mode::Hold,
        Some((65536, 10)),
    );
    let first = f.view(|v| {
        v.eq.applied.is_some()
            && v.playback
                .as_ref()
                .is_some_and(|p| p.state == DeviceState::Playing)
    });
    let old = first.eq.applied.unwrap();
    let revision = f.save(c::ProfileAction::SetPreamp {
        profile: old.key.profile_id,
        branch: c::PreampBranch::Applied,
        value: c::PreampDb::new(-3.).unwrap(),
    });
    let deferred = f.view(|v| v.eq.deferred.is_some_and(|d| d.document == revision));
    assert_eq!(deferred.eq.applied.as_ref().unwrap().key, old.key);
    f.command(|| Command::Pause);
    f.view(|v| {
        v.playback
            .as_ref()
            .is_some_and(|p| p.state == DeviceState::Paused && p.worker_completed)
    });
    f.command(|| Command::Play);
    let resumed = f.view(|v| {
        v.eq.applied
            .as_ref()
            .is_some_and(|a| a.key.identity.output_epoch != old.key.identity.output_epoch)
    });
    assert_eq!(
        resumed.eq.applied.as_ref().unwrap().key.document_revision,
        old.key.document_revision
    );
    assert!(resumed.eq.deferred.is_some());
    let playback = resumed.playback.as_ref().unwrap();
    f.command(|| Command::Seek {
        seconds: 0.01,
        track: resumed.playing.unwrap(),
        generation: playback.generation,
        source_session: playback.source_session,
    });
    let sought = f.view(|v| {
        v.eq.applied.as_ref().is_some_and(|a| {
            a.key.identity.output_epoch
                != resumed
                    .eq
                    .applied
                    .as_ref()
                    .unwrap()
                    .key
                    .identity
                    .output_epoch
        })
    });
    assert_eq!(
        sought.eq.applied.as_ref().unwrap().key.document_revision,
        old.key.document_revision
    );
    assert!(sought.eq.deferred.is_some());
    let generation = sought.playback.as_ref().unwrap().generation;
    f.trace.freeze.store(false, Ordering::Release);
    let progressed = f.view(|v| {
        v.playback
            .as_ref()
            .is_some_and(|p| p.generation == generation && p.played_position_frames > 441)
    });
    let proof = {
        let sessions = f.trace.sessions.lock().unwrap();
        let st = sessions.last().unwrap().lock().unwrap();
        let (meta, offset, _) = st.pre_eq_spans.first().unwrap();
        assert_eq!(
            meta.identity,
            sought.eq.applied.as_ref().unwrap().key.identity
        );
        assert_eq!(meta.output_span.start + *offset as u64, 480);
        assert_eq!(meta.presentation.start, 441);
        assert_eq!(meta.output_phase, pcm::Fraction::ZERO);
        let tap = f.root.join("seek-pre-eq.f64");
        write_f64(&tap, &st.pre_eq_f64);
        serde_json::json!({"case":name,"first_output_frame":480,"source_seek_frame":441,"played_source_frame":progressed.playback.as_ref().unwrap().played_position_frames,"tap":tap,"tap_frames":st.pre_eq_f64.len()/2,"saved_not_promoted":true,"new_output_epoch":meta.identity.output_epoch,"original_join":true})
    };
    f.finish(false);
    rows.push(proof);
    let negative: serde_json::Value =
        serde_json::from_slice(&fs::read(fixture_root.join("NEGATIVES.json")).unwrap()).unwrap();
    for entry in negative["nonfinite_sources"].as_array().unwrap() {
        let name = format!("negative-{}", entry["id"].as_str().unwrap());
        let media = Path::new(entry["media"]["path"].as_str().unwrap());
        let mut setup = Settings::default();
        setup.audio.config.force_f64 = true;
        let f = super::start_media_settings_capture(
            &root.join(&name),
            media,
            setup,
            output::Mode::Normal,
            Some((65536, 10)),
        );
        let v = terminal(&f);
        assert!(v.playback.as_ref().unwrap().failure.is_some());
        assert!(v.eq.applied.is_none());
        for s in f.trace.sessions.lock().unwrap().iter() {
            let st = s.lock().unwrap();
            assert_eq!((st.submitted, st.starts), (0, 0));
        }
        f.finish(false);
        rows.push(serde_json::json!({"case":name,"provider_error_not_eof":true,"no_write_start_applied":true,"original_join":true}));
    }
    let media = root.join("one-frame96.wav");
    let mut bytes = Vec::new();
    bytes.extend(b"RIFF");
    bytes.extend(44u32.to_le_bytes());
    bytes.extend(b"WAVEfmt ");
    bytes.extend(16u32.to_le_bytes());
    bytes.extend(1u16.to_le_bytes());
    bytes.extend(2u16.to_le_bytes());
    bytes.extend(96000u32.to_le_bytes());
    bytes.extend(768000u32.to_le_bytes());
    bytes.extend(8u16.to_le_bytes());
    bytes.extend(32u16.to_le_bytes());
    bytes.extend(b"data");
    bytes.extend(8u32.to_le_bytes());
    bytes.extend(0x40000001i32.to_le_bytes());
    bytes.extend((-1i32).to_le_bytes());
    fs::write(&media, bytes).unwrap();
    let mut setup = Settings::default();
    setup.audio.config.force_f64 = true;
    let f = super::start_media_settings_capture(
        &root.join("actual-one-frame-zero-output"),
        &media,
        setup,
        output::Mode::Normal,
        Some((65536, 10)),
    );
    let v = completed(&f, true);
    assert!(v.eq.applied.is_none());
    let p = v.playback.as_ref().unwrap();
    assert_eq!(p.submitted_content_frames, 0);
    assert!(p.failure.is_none() && p.teardown_failure.is_none());
    f.finish(false);
    rows.push(serde_json::json!({"case":"actual-one-frame96-Finish","source_frames":1,"retained_frames":0,"false_applied":false,"original_join":true}));
    // Public manual Next after an actual zero-output EOF is a fresh q=0 start.
    // Fractional automatic handoff phases remain outside this startup tranche.
    let mut setup = Settings::default();
    setup.audio.config.force_f64 = true;
    let f = super::start_media_settings_capture(
        &root.join("actual-one-frame-manual-Next"),
        &media,
        setup,
        output::Mode::Normal,
        Some((65536, 10)),
    );
    let first = completed(&f, true);
    assert!(first.eq.applied.is_none());
    assert_eq!(first.playback.as_ref().unwrap().submitted_content_frames, 0);
    let second = f.path.with_file_name("successor-seven.wav");
    let mut second_bytes = fs::read(&media).unwrap();
    second_bytes[4..8].copy_from_slice(&92u32.to_le_bytes());
    second_bytes[40..44].copy_from_slice(&56u32.to_le_bytes());
    for _ in 1..7 {
        second_bytes.extend(0x40000001i32.to_le_bytes());
        second_bytes.extend((-1i32).to_le_bytes());
    }
    fs::write(&second, &second_bytes).unwrap();
    let prior = first.import.request_id;
    f.command(|| Command::Import(second.clone()));
    f.view(|v| {
        v.import.request_id > prior
            && v.import.finished()
            && v.import.completion_fence
            && v.import.retired
            && v.count == 2
            && v.page.is_some()
    });
    f.command(|| Command::Next);
    let v = f.view(|v| {
        v.playing != first.playing
            && v.playback
                .as_ref()
                .is_some_and(|p| p.worker_completed && p.state == DeviceState::Ended)
    });
    let applied = v.eq.applied.as_ref().unwrap();
    assert_eq!(applied.key.source.stream.total_frames, Some(7));
    assert_eq!(applied.key.precision, pcm::Precision::F64);
    assert_eq!(v.playback.as_ref().unwrap().submitted_content_frames, 3);
    let proof = {
        let sessions = f.trace.sessions.lock().unwrap();
        assert_eq!(
            sessions[0]
                .lock()
                .unwrap()
                .input_spec
                .exact_presentation_total,
            Some(1)
        );
        let captured: usize = sessions
            .iter()
            .map(|st| st.lock().unwrap().pre_eq_f64.len())
            .sum();
        assert_eq!(captured, 6);
        captured
    };
    f.finish(false);
    assert_eq!(fs::read(&second).unwrap(), second_bytes);
    rows.push(serde_json::json!({"case":"actual-one-frame96-manual-Next-seven-frame96","zero_retained_predecessor_frames":1,"successor_source_frames":7,"retained_frames":3,"captured_f64_scalars":proof,"applied_only_successor":true,"original_join":true,"automatic_fractional_handoff":"outside initial-zero-phase startup scope"}));
    rows.rows
}
pub(crate) fn run() {
    let args: Vec<_> = std::env::args().collect();
    assert_eq!(args.len(), 6);
    assert!(matches!(
        &*args[1],
        "--run-f64-startup-semantic"
            | "--run-f64-controls-semantic"
            | "--run-f64-controls-remaining"
            | "--run-f64-startup-remaining"
            | "--run-f64-ingress-comparison"
            | "--run-f64-absence-controls"
            | "--run-f64-numerical-refusal"
    ));
    assert_eq!((&*args[2], &*args[4]), ("--f64-fixtures", "--f64-output"));
    let fixture_root = fs::canonicalize(&args[3]).unwrap();
    let allowed = fs::canonicalize(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("dev/artifacts/force-f64-fixtures-20261024-r1"),
    )
    .unwrap();
    assert!(fixture_root.starts_with(allowed));
    let exe = std::env::current_exe().unwrap();
    let root = exe.parent().unwrap();
    assert_eq!(PathBuf::from(&args[5]), root.join("data/report.json"));
    assert!(!root.join("data").exists() && !root.join("cases").exists());
    unsafe { crate::playback::runtime::initialize() };
    fs::create_dir(root.join("data")).unwrap();
    fs::create_dir(root.join("cases")).unwrap();
    let runtime = crate::playback::runtime::get();
    fs::write(root.join("data/runtime.json"),serde_json::to_vec_pretty(&serde_json::json!({"available":runtime.available(),"reason":runtime.unavailable_reason(),"set_id":runtime.set_id(),"compiled_approval":kouphonic_ffmpeg_host::approved().ok(),"loaded":super::f32_startup::loaded_runtime(root)})).unwrap()).unwrap();
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(fixture_root.join("APPLICATION_MATRIX.json")).unwrap())
            .unwrap();
    let entries = manifest["cases"].as_array().unwrap();
    assert_eq!(entries.len(), 35);
    let mut rows = Vec::new();
    if args[1] != "--run-f64-controls-semantic"
        && args[1] != "--run-f64-controls-remaining"
        && args[1] != "--run-f64-numerical-refusal"
    {
        for (index, entry) in entries.iter().enumerate() {
            if args[1] == "--run-f64-absence-controls"
                && ![
                    "f32-wave48-force",
                    "signed32-aiff441-force",
                    "native-f64-wave96000-force",
                    "alac24-441-force",
                    "wavpack24-48-force",
                    "flac16-44100-force",
                    "flac24-96000-force",
                    "flac24-48000-force",
                    "signed32-wavpack48-adaptive",
                    "signed32-wavpack48-force",
                ]
                .contains(&entry["id"].as_str().unwrap())
            {
                continue;
            }
            if args[1] == "--run-f64-startup-remaining" && index < 23 {
                continue;
            }
            if args[1] == "--run-f64-ingress-comparison"
                && entry["fixture"]["native_expected"]["class_name"] != "F32"
            {
                continue;
            }
            let name = entry["id"].as_str().unwrap();
            println!("F64_STARTUP {name}");
            let fixture = &entry["fixture"];
            let media = Path::new(fixture["media"]["path"].as_str().unwrap());
            assert!(
                kouphonic_ffmpeg_host::hash(&fs::read(media).unwrap())
                    .unwrap()
                    .eq_ignore_ascii_case(fixture["media"]["sha256"].as_str().unwrap())
            );
            let (raw, proof) = match upstream(media, entry, 0) {
                Ok(v) => v,
                Err(e) => {
                    assert!(
                        !runtime.available(),
                        "present-runtime upstream failure {name}: {e}"
                    );
                    rows.push(
                        serde_json::json!({"case":name,"status":"provider-refused","reason":e}),
                    );
                    continue;
                }
            };
            let (suffix, seek) = upstream(media, entry, 147).unwrap();
            assert_eq!(suffix, raw[294..]);
            if args[1] == "--run-f64-ingress-comparison" {
                let mut adaptive = entry.clone();
                adaptive["precision_policy"] = serde_json::json!("Adaptive");
                let (normal, adaptive_proof) = upstream(media, &adaptive, 0).unwrap();
                assert_eq!(
                    normal.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                    raw.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
                );
                rows.push(serde_json::json!({"case":name,"status":"ingress-compared","frames":fixture["frames"],"exact_adaptive_force_f64_normalized_bits":true,"force":proof,"adaptive":adaptive_proof,"original_source_joins":true}));
                continue;
            }
            let frames = entry["retained_frames"].as_u64().unwrap();
            let capacity = (frames + 12000 + 2400 + 480) as usize * 2;
            let f = super::start_media_settings_capture(
                &root.join("cases").join(name),
                media,
                settings(entry),
                output::Mode::Normal,
                Some((capacity, 10)),
            );
            // Reused16-second sources need a finite diagnostic observer beyond
            // the historical20s short-fixture bound in unoptimized32-section
            // F64. This is no product timeout or physical timing qualification.
            let v = f.view_with_timeout(
                |v| {
                    v.playback
                        .as_ref()
                        .is_some_and(|p| p.worker_completed && p.state == DeviceState::Ended)
                },
                Duration::from_secs(90),
            );
            let applied = v.eq.applied.as_ref().unwrap();
            assert_eq!(applied.key.precision, pcm::Precision::F64);
            assert_eq!(applied.key.rate, 48000);
            assert!(applied.accepted_span.matches(&applied.key));
            let gain = v.eq.gains.applied().unwrap().facts();
            let db = gain.numerical().effective_db;
            let factory = entry["profile"] == "factory";
            let disabled = entry["mode"] == "Disabled";
            let requested_db = if factory {
                0.
            } else if disabled {
                -6.
            } else {
                fixture["metadata_expected"]["selected_db"]
                    .as_f64()
                    .unwrap_or(-6.)
            };
            let numerical = gain.numerical();
            let profile = v.eq.saved.active_profile().unwrap();
            let headroom = if fixture["rate"] == 48000 { 0. } else { 6. };
            assert_eq!(numerical.requested_db, requested_db);
            assert_eq!(numerical.headroom_db, headroom);
            let reduction = if profile.suppress_boosts {
                (requested_db + numerical.peak_db + headroom).max(0.)
            } else {
                0.
            };
            assert_eq!(numerical.reduction_db, reduction);
            let expected_db = requested_db - reduction;
            assert_eq!(db, expected_db, "truthful source RG {name}: {gain:?}");
            if !factory && !disabled {
                assert!(
                    gain.selection().selected.is_some(),
                    "carrier RG missing {name}: {gain:?}"
                );
            }
            if name.contains("opus48") {
                assert_eq!(
                    gain.header(),
                    &crate::application::eq::EqHeaderGainStatus::Qualified { q78: 1536 }
                );
            }
            let row = {
                let sessions = f.trace.sessions.lock().unwrap();
                let st = sessions[0].lock().unwrap();
                assert!(st.capture_failure.is_none());
                assert_eq!(st.pre_eq_f64.len() as u64, frames * 2);
                assert!(st.pre_eq.is_empty());
                assert_eq!(
                    v.playback.as_ref().unwrap().submitted_content_frames,
                    frames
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
                native_matches(st.input_spec.native, &fixture["native_expected"]);
                assert_eq!(st.decision.processing_precision, pcm::Precision::F64);
                let tap = f.root.join("pre-eq.f64");
                let before = f.root.join("source-normalized.f64");
                let actual = f.root.join("actual.f32");
                write_f64(&tap, &st.pre_eq_f64);
                write_f64(&before, &raw);
                fs::write(
                    &actual,
                    st.samples[..frames as usize * 2]
                        .iter()
                        .flat_map(|v| v.to_le_bytes())
                        .collect::<Vec<_>>(),
                )
                .unwrap();
                let resources = st.resources.unwrap();
                serde_json::json!({"case":name,"status":"completed","frames":frames,"source_frames":fixture["frames"],"rate":fixture["rate"],"db":db,"kind":if factory{"flat"}else{"cuts32"},"tap":tap,"upstream_capture":before,"actual":actual,"native":applied.key.source.stream.native,"identity":format!("{:?}",applied.key.identity),"source_stream":applied.key.source.stream,"gain":format!("{gain:?}"),"upstream":proof,"seek":seek,"pool_charge":resources.0.prepared_bytes,"slot_frames":resources.0.slot_frames,"native_staging_bytes":resources.1,"render_allocations":st.render_allocations,"recorder_capacity_samples":capacity,"original_application_join":true})
            };
            f.finish(false);
            rows.push(row);
            fs::write(
                root.join("data/report.partial.json"),
                serde_json::to_vec_pretty(&rows).unwrap(),
            )
            .unwrap();
        }
    }
    let control_rows = if args[1] == "--run-f64-controls-semantic"
        || args[1] == "--run-f64-controls-remaining"
        || args[1] == "--run-f64-numerical-refusal"
    {
        controls(
            &root.join("cases"),
            entries,
            &fixture_root,
            args[1] == "--run-f64-controls-remaining",
            args[1] == "--run-f64-numerical-refusal",
        )
    } else {
        Vec::new()
    };
    let tuple = policy::Tuple::new(
        48000,
        3,
        pcm::Encoding::Float32,
        policy::HeaderForm::Extensible,
    )
    .unwrap();
    let render_accounting =
        t::dsp::Facade::requested_resource_accounting(tuple, 2400, pcm::Precision::F64, 19200)
            .unwrap();
    // One extra off-render constructor is solely an accounting control. Actual
    // Application owners above separately completed their allocation/retirement.
    let constructor_charge = t::dsp::Facade::resource_control_constructor_charge(
        tuple,
        2400,
        pcm::Precision::F64,
        19200,
    )
    .unwrap();
    assert_eq!(
        render_accounting["charged_bytes"].as_u64().unwrap(),
        constructor_charge as u64
    );
    fs::write(root.join("data/report.json"),serde_json::to_vec_pretty(&serde_json::json!({"cases":rows,"controls":control_rows,"accounting":super::super::accounting::report(),"f64_render_accounting":render_accounting,"off_render_constructor_charge":constructor_charge,"native_audio":false})).unwrap()).unwrap();
}
