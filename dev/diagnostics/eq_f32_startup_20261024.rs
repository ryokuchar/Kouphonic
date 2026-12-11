//! GPL-3.0-only. Actual Application/provider/Pipeline/compiler, fake output only.
use super::*;

fn capture_samples(content_frames: u64) -> usize {
    // At the declared10ms fake clock, the existing250ms successor window can
    // append at most12000 frames. Include one actual buffer and service period.
    // This is recorder storage only; product buffers/deadlines stay unchanged.
    usize::try_from((content_frames + 12000 + 2400 + 480) * 2).unwrap()
}

fn start_media_settings(root: &Path, media: &Path, settings: Settings, mode: output::Mode) -> Case {
    // These controls use at most10001 source frames at44.1/48k. Reserve their
    // complete output plus EOF padding explicitly, independent of filename.
    super::start_media_settings_capture(
        root,
        media,
        settings,
        mode,
        Some((capture_samples(10001 * 48000 / 44100), 10)),
    )
}

fn capture_overflow_controls(root: &Path, fixtures: &Path) -> Vec<serde_json::Value> {
    let mut rows = Vec::new();
    for (name, capacity, early) in [
        ("capture-overflow-early", 1024, true),
        ("capture-overflow-aac32777", 65536, false),
    ] {
        let f = super::start_media_settings_capture(
            &root.join(name),
            &fixtures.join("f32-promoted-aac-edit.mp4"),
            Settings {
                volume_percent: 100,
                ..Default::default()
            },
            output::Mode::Normal,
            Some((capacity, 10)),
        );
        let v = terminal(&f);
        let p = v.playback.as_ref().unwrap();
        assert!(p.failure.is_some());
        assert!(p.teardown_failure.is_none() && p.output_stop_acknowledged);
        assert_eq!(v.eq.applied.is_none(), early);
        let (failure, submitted, starts) = {
            let sessions = f.trace.sessions.lock().unwrap();
            let s = sessions[0].lock().unwrap();
            let failure = s.capture_failure.unwrap();
            assert!(failure.1 > failure.2 && failure.2 == capacity);
            assert_eq!(s.starts == 0, early);
            (failure, s.submitted, s.starts)
        };
        if early {
            no_write(&f);
        }
        f.finish(false);
        rows.push(serde_json::json!({"case":name,"capture_failure":failure,"submitted_before_failure":submitted,"starts":starts,"applied":!early,"original_application_cleanup_proved":true,"original_process_wait_is_separate":true,"no_output_thread_panic":true}));
    }
    rows
}

// Test-only current-process observation. No loader, process inventory or native
// audio call: observe only the already admitted exact manifest module basenames.
pub(super) fn loaded_runtime(root: &Path) -> Vec<serde_json::Value> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
    let manifest = kouphonic_ffmpeg_host::approved().unwrap();
    manifest.nodes.iter().map(|node| {
        let wide: Vec<_> = node.name.encode_utf16().chain(Some(0)).collect();
        let handle = unsafe { GetModuleHandleW(wide.as_ptr()) };
        if handle.is_null() {
            return serde_json::json!({"name":node.name,"loaded":false});
        }
        let mut path = vec![0u16; 32768];
        let len = unsafe { GetModuleFileNameW(handle, path.as_mut_ptr(), path.len() as u32) } as usize;
        assert!(len > 0 && len < path.len());
        let actual = fs::canonicalize(PathBuf::from(std::ffi::OsString::from_wide(&path[..len]))).unwrap();
        let expected = fs::canonicalize(root.join("native/ffmpeg").join(&node.name)).unwrap();
        assert_eq!(actual, expected);
        let bytes = fs::read(&actual).unwrap();
        let sha = kouphonic_ffmpeg_host::hash(&bytes).unwrap();
        assert_eq!(bytes.len() as u64, node.bytes);
        assert!(sha.eq_ignore_ascii_case(&node.sha256));
        let file_identity = crate::import_source::identify(&actual).unwrap().path_key;
        serde_json::json!({"name":node.name,"loaded":true,"origin":actual,"bytes":bytes.len(),"sha256":sha,"file_identity":file_identity})
    }).collect()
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
fn no_write(f: &Case) {
    for s in f.trace.sessions.lock().unwrap().iter() {
        let s = s.lock().unwrap();
        assert_eq!((s.submitted, s.starts), (0, 0));
    }
}
fn controls(root: &Path, fixtures: &Path) -> Vec<serde_json::Value> {
    let mut rows = Vec::new();
    for rate in [48000, 44100] {
        let media = fixtures.join(format!("f32-wave-{rate}.wav"));
        for mode in [
            output::Mode::ForceF64,
            output::Mode::Endpoint,
            output::Mode::Period,
            output::Mode::Buffer,
            output::Mode::Encoding,
        ] {
            let name = format!("refusal-{rate}-{mode:?}");
            let f = start_media_settings(&root.join(&name), &media, Settings::default(), mode);
            let v = terminal(&f);
            assert!(matches!(
                v.playback.as_ref().unwrap().failure,
                Some(DeviceFailure::InitialDspRejected(_))
            ));
            assert!(v.eq.applied.is_none());
            no_write(&f);
            f.finish(false);
            rows.push(serde_json::json!({"case":name,"write_start_applied":false}));
        }
        for mode in [
            output::Mode::WriteFail,
            output::Mode::StartFail,
            output::Mode::CloseFail,
        ] {
            let name = format!("failure-{rate}-{mode:?}");
            let f = start_media_settings(&root.join(&name), &media, Settings::default(), mode);
            let v = terminal(&f);
            if mode == output::Mode::WriteFail {
                assert!(v.eq.applied.is_none());
                no_write(&f);
            } else {
                assert!(
                    v.eq.applied
                        .as_ref()
                        .is_some_and(|a| a.accepted_span.matches(&a.key))
                );
            }
            assert!(
                v.playback.as_ref().unwrap().failure.is_some()
                    || v.playback.as_ref().unwrap().teardown_failure.is_some()
            );
            rows.push(serde_json::json!({"case":name,"applied":v.eq.applied.is_some(),"failure":format!("{:?}",v.playback.as_ref().unwrap().failure),"cleanup":format!("{:?}",v.playback.as_ref().unwrap().teardown_failure)}));
            f.finish(mode == output::Mode::CloseFail);
        }
        for close in [false, true] {
            let name = format!("cancel-pending-{rate}-{close}");
            let f = start_media_settings(
                &root.join(&name),
                &media,
                Settings::default(),
                output::Mode::BarrierHold,
            );
            wait("F32 actual preStart barrier", || {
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
        let name = format!("deferred-resume-seek-{rate}");
        let f = start_media_settings(
            &root.join(&name),
            &media,
            Settings::default(),
            output::Mode::Hold,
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
        f.finish(false);
        rows.push(serde_json::json!({"case":name,"saved_not_promoted":true,"new_pipeline_after_seek":true}));
    }
    for kind in ["conflict", "unavailable"] {
        let name = format!("metadata-{kind}");
        let f = start_media_settings(
            &root.join(&name),
            &fixtures.join(format!("f32-wave-{kind}.wav")),
            Settings::default(),
            output::Mode::Normal,
        );
        let v = completed(&f, true);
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
    assert_eq!(
        (&*args[1], &*args[2], &*args[4]),
        (
            "--run-f32-startup-semantic",
            "--f32-fixtures",
            "--f32-output"
        )
    );
    let exe_root = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    if exe_root.join("fixtures/CODEC_MATRIX.json").is_file() {
        super::codec_runtime::run(&args);
        return;
    }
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
    let policy = runtime.header_gain_policy();
    fs::write(root.join("data/runtime.json"),serde_json::to_vec_pretty(&serde_json::json!({"available":runtime.available(),"reason":runtime.unavailable_reason(),"set_id":runtime.set_id(),"mask":runtime.production_mask(),"compiled_approval":kouphonic_ffmpeg_host::approved().ok(),"loaded":loaded_runtime(root),"header_policy":policy.map(|p|serde_json::json!({"revision":p.policy_revision,"runtime_set_sha256":p.runtime_set_sha256,"decoder_policy_sha256":p.decoder_policy_sha256}))})).unwrap()).unwrap();
    println!(
        "F32 runtime available={} reason={}",
        runtime.available(),
        runtime.unavailable_reason()
    );
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(fixtures.join("MANIFEST.json")).unwrap()).unwrap();
    let mut rows = Vec::new();
    for entry in manifest["cases"].as_array().unwrap() {
        let name = entry["name"].as_str().unwrap();
        let kinds = if entry["default_only"].as_bool() == Some(true) {
            vec!["default"]
        } else if name == "f32-opus48" {
            vec!["default", "dense32", "disabled"]
        } else {
            vec!["default", "dense32"]
        };
        for kind in kinds {
            let media = fixtures.join(if kind == "default" {
                entry["media"].as_str().unwrap()
            } else {
                entry["dense_media"].as_str().unwrap()
            });
            let case = format!("{name}-{kind}");
            println!("F32_STARTUP {case}");
            let mut eq = if kind == "dense32" {
                profile("dense32")
            } else {
                c::EqDocument::default()
            };
            let profile_id = eq.active_profile_id;
            if kind == "dense32" {
                eq = eq
                    .apply_action(&c::ProfileAction::SetSuppression {
                        profile: profile_id,
                        enabled: true,
                    })
                    .unwrap();
            }
            if kind == "disabled" {
                eq = eq
                    .apply_action(&c::ProfileAction::SetReplayGainMode {
                        profile: profile_id,
                        mode: c::ReplayGainMode::Disabled,
                    })
                    .unwrap();
            }
            let settings = Settings {
                eq,
                volume_percent: 100,
                ..Default::default()
            };
            let content_frames =
                entry["frames"].as_u64().unwrap() * 48000 / entry["rate"].as_u64().unwrap();
            let capture_samples = capture_samples(content_frames);
            let f = super::start_media_settings_capture(
                &root.join("cases").join(&case),
                &media,
                settings,
                output::Mode::Normal,
                Some((capture_samples, 10)),
            );
            let v = completed(&f, true);
            if kind == "disabled" {
                assert!(v.eq.applied.is_none());
                let row = {
                    let sessions = f.trace.sessions.lock().unwrap();
                    let s = sessions[0].lock().unwrap();
                    assert!(s.capture_failure.is_none());
                    let frames = entry["frames"].as_u64().unwrap();
                    assert_eq!(
                        v.playback.as_ref().unwrap().submitted_content_frames,
                        frames
                    );
                    let actual = f.root.join("actual.f32");
                    fs::write(
                        &actual,
                        s.samples[..frames as usize * 2]
                            .iter()
                            .flat_map(|v| v.to_le_bytes())
                            .collect::<Vec<_>>(),
                    )
                    .unwrap();
                    serde_json::json!({"case":case,"name":name,"kind":kind,"frames":frames,"actual":actual,"applied":false,"decoder_header_preserved":true})
                };
                f.finish(false);
                rows.push(row);
                continue;
            }
            let applied = v.eq.applied.as_ref().unwrap();
            assert_eq!(applied.key.precision, pcm::Precision::F32);
            assert_eq!(applied.key.rate, 48000);
            let native = &applied.key.source.stream.native;
            if let Some(bits) = entry["valid_bits"].as_u64() {
                assert_eq!(
                    *native,
                    crate::metadata::technical::Native::Integer {
                        signed: true,
                        container_bits: 32,
                        valid_bits: bits as u8
                    }
                );
            } else {
                assert_eq!(*native, crate::metadata::technical::Native::F32);
            }
            assert!(applied.accepted_span.matches(&applied.key));
            let gain = v.eq.gains.applied().unwrap().facts();
            if name.starts_with("promoted-aac") && name.ends_with("-skip") {
                assert_ne!(gain.selection().availability, c::GainAvailability::Ready);
                assert!(gain.selection().selected.is_none());
            }
            let db = if kind == "default" {
                0.
            } else {
                entry["dense_db"].as_f64().unwrap()
            };
            assert_eq!(gain.numerical().effective_db, db);
            if name.starts_with("adts-") {
                assert_ne!(gain.selection().availability, c::GainAvailability::Ready);
                assert!(gain.selection().selected.is_none());
                assert_eq!(
                    gain.numerical().effective_db,
                    if kind == "dense32" { -6. } else { 0. }
                );
            } else if kind == "dense32" {
                assert!(gain.selection().selected.is_some());
            }
            if name == "f32-opus48" && kind == "dense32" {
                assert_eq!(
                    gain.header(),
                    &crate::application::eq::EqHeaderGainStatus::Qualified { q78: 1536 }
                );
                let mut stale_policy = runtime.header_gain_policy().unwrap();
                let old_hex = b"B03EBB2EB03618AC52170BB1AF8FC50BAFADAC16190A221F510AE39EDB0AF30B";
                for (i, pair) in old_hex.chunks_exact(2).enumerate() {
                    stale_policy.runtime_set_sha256[i] =
                        u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap();
                }
                let stale = c::HeaderGainFacts {
                    source: applied.key.source.clone(),
                    output_gain_q78: 1536,
                    application: c::HeaderApplication::AppliedOnce,
                    policy: stale_policy,
                };
                assert!(!stale.qualifies(
                    &applied.key.source,
                    runtime.header_gain_policy().unwrap(),
                    1536
                ));
                assert!(
                    crate::application::eq::EqGainFacts::from_prepared(
                        gain.selection().clone(),
                        gain.numerical(),
                        &applied.key.source,
                        Some(&stale),
                        runtime.header_gain_policy()
                    )
                    .is_err()
                );
            }
            let row = {
                let sessions = f.trace.sessions.lock().unwrap();
                let s = sessions[0].lock().unwrap();
                assert!(s.capture_failure.is_none());
                let frames =
                    entry["frames"].as_u64().unwrap() * 48000 / entry["rate"].as_u64().unwrap();
                assert_eq!(
                    v.playback.as_ref().unwrap().submitted_content_frames,
                    frames
                );
                assert_eq!(
                    v.playback.as_ref().unwrap().played_position_frames,
                    entry["frames"].as_u64().unwrap()
                );
                assert_eq!(v.playback.as_ref().unwrap().starvation_frames, 0);
                assert!(s.samples.len() as u64 >= frames * 2);
                assert_eq!(s.pre_eq.len() as u64, frames * 2);
                let mut ordinal = 0;
                for (meta, offset, n) in &s.pre_eq_spans {
                    assert_eq!(meta.identity, applied.key.identity);
                    assert_eq!(meta.output_span.start + *offset as u64, ordinal);
                    ordinal += *n as u64;
                }
                assert_eq!(ordinal, frames);
                assert_eq!(s.starts, 1);
                assert!(s.first_write < s.first_start);
                assert_eq!(s.render_allocations, 0);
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
                    s.samples[..frames as usize * 2]
                        .iter()
                        .flat_map(|v| v.to_le_bytes())
                        .collect::<Vec<_>>(),
                )
                .unwrap();
                let resources = s.resources.unwrap();
                serde_json::json!({"case":case,"name":name,"kind":kind,"frames":frames,"source_frames":entry["frames"],"played_source_end":v.playback.as_ref().unwrap().played_position_frames,"rate":entry["rate"],"db":db,"tap":tap,"actual":actual,"stream":applied.key.source.stream,"applied":format!("{:?}",applied),"gain":format!("{:?}",v.eq.gains.applied()),"stale_policy_refused":name == "f32-opus48" && kind == "dense32","render_allocations":s.render_allocations,"capture_capacity_samples":capture_samples,"pool_charge":resources.0.prepared_bytes,"native_staging_bytes":resources.1,"all_original_owners_joined":true})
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
    let negative = if manifest["skip_controls"].as_bool() == Some(true) {
        Vec::new()
    } else {
        let mut rows = controls(&root.join("cases"), &fixtures);
        if manifest["capture_overflow_controls"].as_bool() == Some(true) {
            rows.extend(capture_overflow_controls(&root.join("cases"), &fixtures));
        }
        rows
    };
    fs::write(
        root.join("data/report.json"),
        serde_json::to_vec_pretty(
            &serde_json::json!({"provisional":true,"native_audio":false,"cases":rows,"controls":negative}),
        )
        .unwrap(),
    )
    .unwrap();
}
