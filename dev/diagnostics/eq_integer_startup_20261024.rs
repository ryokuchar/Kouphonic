//! GPL-3.0-only. Actual provider integer oracle and Application composition.
//! Fake output only. No WASAPI, COM, GUI, endpoint or volume helper.
use super::*;
use crate::decoder_provider as bridge;
use t::worker::{ChunkConsumer, Provider, ReadStatus, SourceFence};

struct Authority;
impl bridge::Authority for Authority {
    fn validate(&mut self, _: &t::worker::Segment) -> bridge::Result<()> {
        Ok(())
    }
}
struct IntegerCapture {
    identity: pcm::Identity,
    spec: pcm::StreamSpec,
    next: u64,
    pcm: Vec<i32>,
}
impl ChunkConsumer for IntegerCapture {
    fn push(&mut self, i: crate::processing::Input<'_>) -> t::Result<()> {
        assert_eq!(i.identity, self.identity);
        assert_eq!(i.spec, self.spec);
        assert_eq!(i.source_start, self.next);
        assert!(i.frames > 0 && i.frames <= 512);
        let crate::processing::SuppliedSamples::I32(pcm::Samples::Interleaved(v)) = i.samples
        else {
            panic!("Noncanonical integer storage");
        };
        assert_eq!(v.len(), i.frames * 2);
        self.pcm.extend_from_slice(v);
        self.next += i.frames as u64;
        Ok(())
    }
}
fn upstream(
    media: &Path,
    oracle: &[i32],
    bits: u8,
    rate: u32,
    target: u64,
    expected_native: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let mut provider =
        bridge::DecoderProvider::with_runtime(Authority, crate::playback::runtime::get());
    let inspection = provider
        .inspect(
            crate::import_source::identify(media).map_err(|e| format!("{e:?}"))?,
            Default::default(),
        )
        .map_err(|e| format!("inspect: {e:?}"))?;
    let spec = inspection.spec().ok_or("No admitted spec")?;
    let pcm::NativeSample::Integer(native) = spec.native else {
        return Err("Noninteger spec".into());
    };
    assert_eq!(
        native.container_bits() as u64,
        expected_native["container_bits"].as_u64().unwrap()
    );
    assert_eq!(
        native.signed(),
        expected_native["signed"].as_bool().unwrap()
    );
    assert_eq!(
        (native.valid_bits(), spec.rate, spec.layout.mask()),
        (bits, rate, 3)
    );
    let decision = policy::shared_decision(
        policy::EndpointKey {
            id: "headless upstream".into(),
            generation: 9,
        },
        policy::Source {
            rate,
            layout: spec.layout,
            native: spec.native,
        },
        policy::Preferences::default(),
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
        .map_err(|e| format!("register: {e:?}"))?;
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
        .map_err(|e| format!("open: {e:?}"))?;
    let fence = SourceFence {
        identity: segment.identity,
        decode_generation: segment.decode_generation,
    };
    if target > 0 {
        source
            .seek(fence, target)
            .map_err(|e| format!("seek: {e:?}"))?;
    }
    let mut sink = IntegerCapture {
        identity: segment.identity,
        spec,
        next: target,
        pcm: Vec::new(),
    };
    let mut ended = false;
    for _ in 0..oracle.len() + 8 {
        match source.consume(fence, &mut sink) {
            Ok(ReadStatus::Chunk) => (),
            Ok(ReadStatus::VerifiedEnd { source_end }) => {
                assert_eq!(source_end, oracle.len() as u64 / 2);
                ended = true;
                break;
            }
            Err(e) => {
                let _ = source.retire();
                return Err(format!("consume: {e:?}"));
            }
        }
    }
    assert!(ended);
    assert!(
        matches!(source.consume(fence,&mut sink).unwrap(),ReadStatus::VerifiedEnd{source_end} if source_end==oracle.len() as u64/2)
    );
    assert_eq!(sink.pcm, &oracle[target as usize * 2..]);
    assert_eq!(source.decode_generation(), 47);
    source.retire().map_err(|e| format!("retire: {e:?}"))?;
    drop(source);
    provider.unregister(segment.identity).unwrap();
    Ok(
        serde_json::json!({"native":format!("{native:?}"),"spec":format!("{spec:?}"),"frames":sink.next-target,"target":target,"exact_i32_oracle":true,"original_source_retired":true,"registry_released":true}),
    )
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
fn provider_boundaries(fixtures: &Path) -> Vec<serde_json::Value> {
    let m: serde_json::Value =
        serde_json::from_slice(&fs::read(fixtures.join("MANIFEST.json")).unwrap()).unwrap();
    let mut rows = Vec::new();
    for entry in m["controls"].as_array().unwrap() {
        let bytes =
            fs::read(fixtures.join(entry["oracle"]["i32le"]["path"].as_str().unwrap())).unwrap();
        let raw: Vec<i32> = bytes
            .chunks_exact(4)
            .map(|b| i32::from_le_bytes(b.try_into().unwrap()))
            .collect();
        let proof = upstream(
            &fixtures.join(entry["media"].as_str().unwrap()),
            &raw,
            entry["native_expected"]["valid_bits"].as_u64().unwrap() as u8,
            entry["sample_rate"].as_u64().unwrap() as u32,
            0,
            &entry["native_expected"],
        );
        assert!(proof.is_ok(), "valid PCM boundary refused: {proof:?}");
        rows.push(serde_json::json!({"case":entry["id"],"proof":proof,"frames":entry["frames"],"scope":"actual provider full integer/count/stable EOF/retirement"}));
    }
    let shorts: serde_json::Value =
        serde_json::from_slice(&fs::read(fixtures.join("short01/SHORT_CHECKS.json")).unwrap())
            .unwrap();
    for entry in shorts.as_array().unwrap() {
        let bytes = fs::read(
            fixtures
                .join("short01")
                .join(entry["oracle"].as_str().unwrap()),
        )
        .unwrap();
        let raw: Vec<i32> = bytes
            .chunks_exact(4)
            .map(|b| i32::from_le_bytes(b.try_into().unwrap()))
            .collect();
        let bits = entry["bits"].as_u64().unwrap();
        let expected = serde_json::json!({"signed":true,"container_bits":32,"valid_bits":bits});
        let proof = upstream(
            &fixtures
                .join("short01")
                .join(entry["media"].as_str().unwrap()),
            &raw,
            bits as u8,
            entry["rate"].as_u64().unwrap() as u32,
            0,
            &expected,
        );
        if entry["frames"] == 0 {
            assert!(
                proof.is_err(),
                "unusable generator output acquired an audio stream"
            );
        } else {
            assert!(proof.is_ok(), "nonempty short input refused: {proof:?}");
        }
        rows.push(serde_json::json!({"case":entry["id"],"proof":proof,"frames":entry["frames"],"generator_gap":entry["frames"]==0}));
    }
    rows
}
fn no_write(f: &Case) {
    for s in f.trace.sessions.lock().unwrap().iter() {
        let s = s.lock().unwrap();
        assert_eq!((s.submitted, s.starts), (0, 0));
    }
}
fn controls(root: &Path, fixtures: &Path, entries: &[serde_json::Value]) -> Vec<serde_json::Value> {
    let mut rows = Vec::new();
    for (family, rate) in [("wav", 48000), ("aiff", 44100)] {
        let entry = entries
            .iter()
            .find(|e| {
                e["category"] == "composition"
                    && e["family"] == family
                    && e["sample_rate"] == rate
                    && e["provider_native_expected"]["valid_bits"] == 24
                    && e["profile"] == "default"
            })
            .unwrap();
        let media = fixtures.join(entry["media"].as_str().unwrap());
        for mode in [
            output::Mode::ForceF64,
            output::Mode::Endpoint,
            output::Mode::Period,
            output::Mode::Buffer,
            output::Mode::Encoding,
            output::Mode::WriteFail,
            output::Mode::StartFail,
            output::Mode::CloseFail,
        ] {
            let name = format!("control-{family}-{mode:?}");
            let f = super::start_media_settings_capture(
                &root.join(&name),
                &media,
                Settings {
                    volume_percent: 100,
                    ..Default::default()
                },
                mode,
                Some((65536, 10)),
            );
            let v = terminal(&f);
            let p = v.playback.as_ref().unwrap();
            assert!(p.failure.is_some() || p.teardown_failure.is_some());
            if matches!(mode, output::Mode::StartFail | output::Mode::CloseFail) {
                assert!(
                    v.eq.applied
                        .as_ref()
                        .is_some_and(|a| a.accepted_span.matches(&a.key))
                );
            } else {
                assert!(v.eq.applied.is_none());
                no_write(&f);
            }
            rows.push(serde_json::json!({"case":name,"applied":v.eq.applied.is_some(),"failure":format!("{:?}",p.failure),"teardown":format!("{:?}",p.teardown_failure),"original_join":true}));
            f.finish(mode == output::Mode::CloseFail);
        }
        for close in [false, true] {
            let name = format!("control-{family}-cancel-{close}");
            let f = super::start_media_settings_capture(
                &root.join(&name),
                &media,
                Settings::default(),
                output::Mode::BarrierHold,
                Some((65536, 10)),
            );
            wait("integer preStart barrier", || {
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
            no_write(&f);
            f.finish(false);
            rows.push(
                serde_json::json!({"case":name,"write_start_applied":false,"original_join":true}),
            );
        }
        let name = format!("control-{family}-unsafe-bank");
        let f = super::start_media_settings_capture(
            &root.join(&name),
            &media,
            Settings {
                eq: profile("unsafe32"),
                ..Default::default()
            },
            output::Mode::Normal,
            Some((65536, 10)),
        );
        let v = terminal(&f);
        assert!(v.playback.as_ref().unwrap().failure.is_some());
        assert!(v.eq.applied.is_none());
        no_write(&f);
        f.finish(false);
        rows.push(
            serde_json::json!({"case":name,"write_start_applied":false,"original_join":true}),
        );
    }
    {
        let entry = entries
            .iter()
            .find(|e| {
                e["family"] == "aiff"
                    && e["sample_rate"] == 44100
                    && e["provider_native_expected"]["valid_bits"] == 24
                    && e["profile"] == "default"
            })
            .unwrap();
        let media = fixtures.join(entry["media"].as_str().unwrap());
        let name = "integer-aiff-deferred-resume-seek";
        let f = super::start_media_settings_capture(
            &root.join(name),
            &media,
            Settings::default(),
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
        let rev = f.save(c::ProfileAction::SetPreamp {
            profile: old.key.profile_id,
            branch: c::PreampBranch::WithoutGain,
            value: c::PreampDb::new(-3.).unwrap(),
        });
        let deferred = f.view(|v| v.eq.deferred.is_some_and(|d| d.document == rev));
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
        let p = resumed.playback.as_ref().unwrap();
        f.command(|| Command::Seek {
            seconds: 0.01,
            track: resumed.playing.unwrap(),
            generation: p.generation,
            source_session: p.source_session,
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
        let seek_playback = sought.playback.as_ref().unwrap();
        assert_ne!(seek_playback.generation, p.generation);
        assert_eq!(
            sought
                .eq
                .applied
                .as_ref()
                .unwrap()
                .key
                .source
                .stream
                .sample_rate,
            44100
        );
        fs::write(
            root.join(name).join("sought-snapshot.txt"),
            format!("{sought:#?}"),
        )
        .unwrap();
        f.trace.freeze.store(false, Ordering::Release);
        let progressed = f.view(|v| {
            v.playback.as_ref().is_some_and(|p| {
                p.generation == seek_playback.generation && p.played_position_frames > 441
            })
        });
        let observed = progressed.playback.as_ref().unwrap();
        assert!(observed.played_position_frames <= 5009);
        let proof = {
            let sessions = f.trace.sessions.lock().unwrap();
            let last = sessions.last().unwrap().lock().unwrap();
            let (meta, offset, _) = last.pre_eq_spans.first().unwrap();
            assert_eq!(
                meta.identity,
                sought.eq.applied.as_ref().unwrap().key.identity
            );
            assert_eq!(meta.output_span.start + *offset as u64, 480);
            assert_eq!(meta.presentation.start, 441);
            assert_eq!(meta.output_phase, pcm::Fraction::ZERO);
            let tap = root.join(name).join("seek-pre-eq.f32");
            fs::write(
                &tap,
                last.pre_eq
                    .iter()
                    .flat_map(|v| v.to_le_bytes())
                    .collect::<Vec<_>>(),
            )
            .unwrap();
            serde_json::json!({"output_epoch":meta.identity.output_epoch,"first_output_frame":meta.output_span.start+*offset as u64,"source_seek_frame":441,"played_source_frame":observed.played_position_frames,"source_rate":44100,"output_rate":48000,"tap":tap,"tap_frames":last.pre_eq.len()/2})
        };
        fs::write(
            root.join(name).join("seek-proof.json"),
            serde_json::to_vec_pretty(&proof).unwrap(),
        )
        .unwrap();
        f.finish(false);
        rows.push(serde_json::json!({"case":name,"saved_not_promoted":true,"new_pipeline_after_seek":true}));
    }
    fs::write(
        root.parent().unwrap().join("data/controls.partial.json"),
        serde_json::to_vec_pretty(&rows).unwrap(),
    )
    .unwrap();
    for kind in ["conflict", "unavailable"] {
        let name = format!("metadata-{kind}");
        let f = super::prepare_media_settings_capture(
            &root.join(&name),
            &fixtures.join(format!("media/metadata-{kind}.wav")),
            Settings {
                volume_percent: 100,
                ..Default::default()
            },
            output::Mode::Normal,
            Some((65536, 10)),
        );
        f.command(|| Command::Import(f.path.clone()));
        let imported = wait("metadata import retirement", || {
            f.app
                .as_ref()
                .unwrap()
                .snapshot()
                .filter(|v| v.import.retired && v.import.request_id > 0)
        });
        assert_eq!(imported.import.committed, 1);
        let generation = imported.query_generation;
        f.command(|| {
            Command::Query(
                crate::query::Query::new("", crate::query::Direction::Ascending).unwrap(),
            )
        });
        let page = wait("metadata explicit query", || {
            f.app
                .as_ref()
                .unwrap()
                .snapshot()
                .filter(|v| v.query_generation > generation && v.count == 1 && v.page.is_some())
        });
        let track = page.page.as_ref().unwrap().rows()[0].id();
        f.command(|| Command::Select {
            track,
            query_generation: page.query_generation,
        });
        wait("metadata selection", || {
            f.app
                .as_ref()
                .unwrap()
                .snapshot()
                .filter(|v| v.selected == Some(track))
        });
        f.command(|| Command::Play);
        let v = terminal(&f);
        assert!(v.playback.as_ref().unwrap().failure.is_none());
        let gain = v.eq.gains.applied().unwrap().facts();
        assert!(gain.selection().selected.is_none());
        assert_eq!(gain.numerical().effective_db, 0.);
        if kind == "conflict" {
            assert_eq!(gain.selection().availability, c::GainAvailability::Ready);
            assert!(
                gain.selection()
                    .diagnostics
                    .as_slice()
                    .contains(&c::LoudnessReason::Conflict)
            );
        } else {
            assert_eq!(
                gain.selection().availability,
                c::GainAvailability::MetadataUnavailable(c::LoudnessAvailability::Partial)
            );
        }
        rows.push(serde_json::json!({"case":name,"gain":format!("{gain:?}"),"original_join":true}));
        f.finish(false);
    }
    rows
}
pub(crate) fn run() {
    let args: Vec<_> = std::env::args().collect();
    assert_eq!(args.len(), 6);
    let controls_only = args[1] == "--run-integer-controls-semantic";
    assert_eq!(
        (&*args[1], &*args[2], &*args[4]),
        (
            if controls_only {
                "--run-integer-controls-semantic"
            } else {
                "--run-integer-startup-semantic"
            },
            "--integer-fixtures",
            "--integer-output"
        )
    );
    let fixtures = fs::canonicalize(&args[3]).unwrap();
    let allowed = fs::canonicalize(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("dev/artifacts/common-integer-fixtures-20261024-r1"),
    )
    .unwrap();
    assert!(fixtures.starts_with(allowed));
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
        serde_json::from_slice(&fs::read(fixtures.join("COMPOSITIONS.json")).unwrap()).unwrap();
    let mut rows = Vec::new();
    for entry in manifest["cases"].as_array().unwrap() {
        if controls_only {
            continue;
        }
        if entry["category"] != "composition" {
            continue;
        }
        let name = entry["id"].as_str().unwrap();
        println!("INTEGER_STARTUP {name}");
        let media = fixtures.join(entry["media"].as_str().unwrap());
        let bytes = fs::read(&media).unwrap();
        assert!(
            kouphonic_ffmpeg_host::hash(&bytes)
                .unwrap()
                .eq_ignore_ascii_case(entry["media_sha256"].as_str().unwrap())
        );
        let raw =
            fs::read(fixtures.join(entry["oracle"]["i32le"]["path"].as_str().unwrap())).unwrap();
        assert!(
            kouphonic_ffmpeg_host::hash(&raw)
                .unwrap()
                .eq_ignore_ascii_case(entry["oracle"]["i32le"]["sha256"].as_str().unwrap())
        );
        let oracle: Vec<i32> = raw
            .chunks_exact(4)
            .map(|b| i32::from_le_bytes(b.try_into().unwrap()))
            .collect();
        let bits = entry["provider_native_expected"]["valid_bits"]
            .as_u64()
            .unwrap() as u8;
        let rate = entry["sample_rate"].as_u64().unwrap() as u32;
        let frames = entry["frames"].as_u64().unwrap();
        assert_eq!(oracle.len() as u64, frames * 2);
        let proof = upstream(
            &media,
            &oracle,
            bits,
            rate,
            0,
            &entry["provider_native_expected"],
        );
        if let Err(reason) = proof {
            rows.push(serde_json::json!({"case":name,"status":"provider-refused","reason":reason,"application":"unrun"}));
        } else {
            let seek = upstream(
                &media,
                &oracle,
                bits,
                rate,
                511,
                &entry["provider_native_expected"],
            )
            .unwrap();
            let dense = entry["profile"] == "denseRG";
            let mut eq = if dense {
                profile("dense32")
            } else {
                c::EqDocument::default()
            };
            if dense {
                eq = eq
                    .apply_action(&c::ProfileAction::SetSuppression {
                        profile: eq.active_profile_id,
                        enabled: true,
                    })
                    .unwrap();
            }
            let settings = Settings {
                eq,
                volume_percent: 100,
                ..Default::default()
            };
            let output_frames = frames * 48000 / u64::from(rate);
            let capacity = (output_frames as usize + 12000 + 2400 + 480) * 2;
            let f = super::start_media_settings_capture(
                &root.join("cases").join(name),
                &media,
                settings,
                output::Mode::Normal,
                Some((capacity, 10)),
            );
            let v = terminal(&f);
            let p = v.playback.as_ref().unwrap();
            if let Some(error) = p.failure {
                rows.push(serde_json::json!({"case":name,"status":"application-refused","failure":format!("{error:?}"),"upstream":proof.unwrap(),"seek":seek}));
                f.finish(false);
            } else {
                assert_eq!(p.state, DeviceState::Ended);
                assert!(p.teardown_failure.is_none());
                let a = v.eq.applied.as_ref().unwrap();
                assert!(a.accepted_span.matches(&a.key));
                assert_eq!(a.key.precision, pcm::Precision::F32);
                assert_eq!(a.key.source.stream.sample_rate, rate);
                assert_eq!(p.submitted_content_frames, output_frames);
                assert_eq!(p.starvation_frames, 0);
                let gain = v.eq.gains.applied().unwrap().facts();
                let db = entry["expected_loudness"]["applied_profile_gain_db"]
                    .as_f64()
                    .unwrap();
                assert_eq!(gain.numerical().effective_db, db);
                if dense {
                    assert!(gain.selection().selected.is_some());
                } else {
                    assert_eq!(gain.selection().availability, c::GainAvailability::Ready);
                    assert!(gain.selection().selected.is_none());
                }
                assert_eq!(
                    a.key.source.stream.native,
                    crate::metadata::technical::Native::Integer {
                        signed: entry["provider_native_expected"]["signed"]
                            .as_bool()
                            .unwrap(),
                        container_bits: entry["provider_native_expected"]["container_bits"]
                            .as_u64()
                            .unwrap() as u8,
                        valid_bits: bits,
                    }
                );
                let row = {
                    let sessions = f.trace.sessions.lock().unwrap();
                    let s = sessions[0].lock().unwrap();
                    assert!(s.capture_failure.is_none());
                    assert_eq!(s.starts, 1);
                    assert!(s.first_write < s.first_start);
                    assert_eq!(s.render_allocations, 0);
                    assert_eq!(s.pre_eq.len() as u64, output_frames * 2);
                    let mut ordinal = 0;
                    for (meta, offset, n) in &s.pre_eq_spans {
                        assert_eq!(meta.identity, a.key.identity);
                        assert_eq!(meta.output_span.start + *offset as u64, ordinal);
                        ordinal += *n as u64;
                    }
                    assert_eq!(ordinal, output_frames);
                    let tap = f.root.join("pre-eq.f32");
                    let actual = f.root.join("actual.f32");
                    fs::write(
                        &tap,
                        s.pre_eq
                            .iter()
                            .flat_map(|v| v.to_le_bytes())
                            .collect::<Vec<_>>(),
                    )
                    .unwrap();
                    fs::write(
                        &actual,
                        s.samples[..output_frames as usize * 2]
                            .iter()
                            .flat_map(|v| v.to_le_bytes())
                            .collect::<Vec<_>>(),
                    )
                    .unwrap();
                    serde_json::json!({"case":name,"status":"completed","upstream":proof.unwrap(),"seek":seek,"kind":if dense{"dense32"}else{"default"},"rate":rate,"frames":output_frames,"db":db,"tap":tap,"actual":actual,"native":a.key.source.stream.native,"stream":a.key.source.stream,"gain":format!("{gain:?}"),"resources":format!("{:?}",s.resources),"render_allocations":s.render_allocations,"all_original_owners_joined":true})
                };
                f.finish(false);
                rows.push(row);
            }
        }
        fs::write(
            root.join("data/report.partial.json"),
            serde_json::to_vec_pretty(&rows).unwrap(),
        )
        .unwrap();
    }
    let negatives = if runtime.available() {
        controls(
            &root.join("cases"),
            &fixtures,
            manifest["cases"].as_array().unwrap(),
        )
    } else {
        Vec::new()
    };
    let boundaries = if controls_only && runtime.available() {
        provider_boundaries(&fixtures)
    } else {
        Vec::new()
    };
    fs::write(
        root.join("data/report.json"),
        serde_json::to_vec_pretty(
            &serde_json::json!({"native_audio":false,"provisional":true,"cases":rows,"controls":negatives,"provider_boundaries":boundaries}),
        )
        .unwrap(),
    )
    .unwrap();
}
