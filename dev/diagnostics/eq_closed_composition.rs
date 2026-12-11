//! GPL-3.0-only. Explicit harness-free original-startup functional composition.
//! Only deterministic output; no WASAPI, personal media or production admission.
use super::*;
use crate::{eq_contract as c, pcm, playback, test_support::Sandbox};
use std::{path::Path, time::Instant};
#[path = "support/eq_closed_output.rs"]
mod output;

fn until(f: impl FnMut() -> bool) {
    until_stage("Composition owner", f);
}
fn until_stage(stage: &str, mut f: impl FnMut() -> bool) {
    let start = Instant::now();
    while !f() {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "{stage} timed out"
        );
        thread::sleep(Duration::from_millis(1));
    }
}
fn document(target: c::TargetLoudness, mode: c::ReplayGainMode) -> c::EqDocument {
    let mut d = c::EqDocument::default();
    let id = d.active_profile_id;
    for action in [
        c::ProfileAction::SetReplayGainMode { profile: id, mode },
        c::ProfileAction::SetTargetLoudness {
            profile: id,
            target,
        },
        c::ProfileAction::SetPreamp {
            profile: id,
            branch: c::PreampBranch::Applied,
            value: c::PreampDb::new(2.0).unwrap(),
        },
        c::ProfileAction::SetPreamp {
            profile: id,
            branch: c::PreampBranch::WithoutGain,
            value: c::PreampDb::new(-4.0).unwrap(),
        },
    ] {
        d = d.apply_action(&action).unwrap();
    }
    d
}
fn owner(sandbox: &Sandbox, d: c::EqDocument) -> Owner {
    let runtime = crate::playback::runtime::get();
    assert!(runtime.available(), "{}", runtime.unavailable_reason());
    let mut o = super::tests::owner_with_runtime(sandbox, runtime);
    let settings = Settings {
        eq: d.clone(),
        ..Default::default()
    };
    settings::save_settings_owned(&o.paths, &settings, &o.installation).unwrap();
    o.initialize_eq_coordinator(d).unwrap();
    o.view.gain = 1.0;
    o
}
fn imported(o: &Owner, path: &Path) -> crate::worker::LibrarySource {
    imported_track(o, path, 1)
}
fn imported_track(o: &Owner, path: &Path, track: i64) -> crate::worker::LibrarySource {
    let request = o.library.try_import(path).unwrap();
    println!("FIXTURE_IMPORT admitted track={track} request={request}");
    until_stage("Fixture import completion fence", || {
        let p = o.library.import_progress();
        p.request_id == request && p.finished() && p.completion_fence
    });
    println!(
        "FIXTURE_IMPORT fenced track={track} progress={:?}",
        o.library.import_progress()
    );
    o.library
        .try_source(TrackId::new(track).unwrap(), 31)
        .unwrap();
    println!("FIXTURE_SOURCE admitted track={track} request=31");
    let mut found = None;
    until_stage("Fixture source result", || {
        if let Some(LibraryResult::Source {
            request_id: 31,
            source,
            ..
        }) = o.library.try_result()
        {
            println!(
                "FIXTURE_SOURCE reply track={track} source_present={}",
                source.is_some()
            );
            found = source;
        }
        found.is_some()
    });
    found.unwrap()
}
fn start(
    o: &mut Owner,
    source: &crate::worker::LibrarySource,
    trace: &Arc<output::Trace>,
    bits: u16,
    channels: u16,
    frames: u64,
) {
    start_mode(o, source, trace, bits, channels, frames, false);
}
fn start_mode(
    o: &mut Owner,
    source: &crate::worker::LibrarySource,
    trace: &Arc<output::Trace>,
    bits: u16,
    channels: u16,
    frames: u64,
    continuous: bool,
) {
    let sink = trace.clone();
    let player = DevicePlayback::with_output_factory(
        o.audio_engine.handle(),
        EndpointPolicy::Default,
        Box::new(move |_, generation| {
            Ok((
                crate::platform::output_events::Factory::wrap(output::Factory {
                    trace: sink.clone(),
                    generation,
                }),
                output::signals(),
            ))
        }),
    )
    .unwrap();
    player.enable_eq_lifecycle().unwrap();
    if continuous {
        player.enable_continuous();
    }
    o.playback = Some(player);
    o.eq_composition_capture();
    o.playback
        .as_mut()
        .unwrap()
        .play_source(
            source,
            DecoderFormat {
                sample_rate: 48000,
                channels,
                bits_per_sample: bits,
                total_frames: frames,
            },
            o.library.database_generation(),
            1,
        )
        .unwrap();
}
fn tick(o: &mut Owner) -> DeviceSnapshot {
    o.eq_composition_tick();
    o.refresh_playback_snapshot().unwrap()
}
fn close(o: &mut Owner) {
    o.close_output();
    until_stage("Original output retirement", || {
        o.eq_composition_tick();
        o.poll_retirement();
        o.retiring.is_none()
    });
    assert!(o.playback_join_failures.first.is_none());
    assert!(!o.eq_lifecycle_failed());
}
fn close_after_clock_failure(o: &mut Owner) {
    let prior_gain = o.view.eq.gains.applied().unwrap().clone();
    let prior_profile = o.view.eq.applied.as_ref().unwrap().clone();
    o.close_output();
    until_stage("Original clock-failed output retirement", || {
        o.eq_composition_tick();
        o.poll_retirement();
        o.retiring.is_none()
    });
    assert!(
        o.eq_lifecycle_failed(),
        "Unknown final clock must retain the unsafe proof and refuse reusable ACK"
    );
    let (generation, error) = o
        .playback_join_failures
        .first
        .as_ref()
        .expect("Persistent clock failure must remain visible after original join");
    let (teardown_generation, teardown) = o
        .playback_join_failures
        .teardown
        .as_ref()
        .expect("Actual original final-clock teardown diagnostic");
    assert_eq!(generation, teardown_generation);
    assert_eq!(*generation, teardown.stream_generation);
    // Renderer quiesce includes the final clock read. Its Clock error is
    // retained as cleanup/WaitFailed even though the inner device halted.
    assert_eq!(
        teardown.halt_error,
        Some(crate::playback::device::NativeError::WaitFailed)
    );
    assert!(teardown.close_error.is_none());
    assert_eq!(
        teardown.clock_error,
        Some(crate::playback::device::DeviceFailure::Transport)
    );
    assert!(
        teardown.release_failed(),
        "Failed final quiescence is not a reusable retirement proof"
    );
    assert!(Arc::ptr_eq(o.view.eq.gains.applied().unwrap(), &prior_gain));
    assert!(Arc::ptr_eq(
        o.view.eq.applied.as_ref().unwrap(),
        &prior_profile
    ));
    assert!(prior_gain.matches_applied(&prior_profile));
    assert!(o.playback.is_none() && o.retiring.is_none());
    println!(
        "CLOCK original join completed; retained stream generation={generation} error={error:?}; native close completed; final halt/clock quiescence failed; unsafe proof retained and restart-required policy preserved"
    );
    assert!(
        o.output_teardown_unavailable(),
        "No fresh playback permission may hide retained teardown failure"
    );
}

fn opus(
    root: &Path,
    name: &str,
    target: c::TargetLoudness,
    mode: c::ReplayGainMode,
    scheme: Option<c::GainScheme>,
    raw: f64,
    requested: f64,
) {
    let sandbox = Sandbox::new("eq-composed-opus");
    let mut o = owner(&sandbox, document(target, mode));
    let source = imported(&o, &root.join(name).with_extension("ogg"));
    let trace = Arc::new(output::Trace::default());
    trace.buffer_frames.store(512, Ordering::Release);
    start(&mut o, &source, &trace, 32, 2, 32777);
    let mut applied = None;
    until(|| {
        let snapshot = tick(&mut o);
        assert!(
            snapshot.failure.is_none(),
            "{snapshot:?}; {}",
            o.view.eq.audio_message
        );
        if let Some(g) = o.view.eq.gains.applied() {
            applied = Some(g.clone());
            true
        } else {
            false
        }
    });
    let applied = applied.unwrap();
    let facts = applied.facts();
    let selection = facts.selection();
    assert_eq!(selection.target, target);
    assert_eq!(selection.requested_mode, mode);
    assert_eq!(selection.selected.map(|s| s.scheme), scheme);
    if let Some(s) = selection.selected {
        assert_eq!(s.raw_db, raw);
        assert_eq!(s.scope, c::GainScope::Track);
        assert!(s.matching_peak.is_none());
    }
    assert_eq!(selection.requested_db, requested);
    assert_eq!(facts.numerical().requested_db, requested);
    assert_eq!(facts.header(), &EqHeaderGainStatus::Qualified { q78: 1536 });
    assert!(applied.matches_applied(o.view.eq.applied.as_ref().unwrap()));
    assert_eq!(
        applied.key().source,
        c::SourceVersion::from_facts(&source.technical).unwrap()
    );
    let mut end = None;
    until(|| {
        let s = tick(&mut o);
        assert!(s.failure.is_none(), "{s:?}");
        if s.state == DeviceState::Ended && !o.playback.as_ref().unwrap().eq_lifecycle_pending() {
            end = Some(s);
            true
        } else {
            false
        }
    });
    let end = end.unwrap();
    assert_eq!(end.played_position_frames, 32777);
    assert_eq!(end.submitted_content_frames, 32777);
    let stats = trace.sessions.lock().unwrap();
    assert_eq!(stats.len(), 1);
    let stats = stats[0].lock().unwrap();
    assert!(stats.closed);
    let reference = std::fs::read(root.join(name).with_extension("pcm")).unwrap();
    assert_eq!(reference.len(), 32777 * 2 * 4);
    // The independent source has no both-zero frames. R's actual silence
    // counters therefore uniquely distinguish physical starvation/padding from
    // source content; Applied's physical span is not a content-origin stamp.
    let reference: Vec<[f32; 2]> = reference
        .chunks_exact(8)
        .map(|b| {
            [
                f32::from_le_bytes(b[..4].try_into().unwrap()),
                f32::from_le_bytes(b[4..].try_into().unwrap()),
            ]
        })
        .collect();
    assert!(reference.iter().all(|r| r.iter().any(|v| *v != 0.0)));
    let content: Vec<&[f64]> = stats
        .samples
        .chunks_exact(2)
        .filter(|r| r.iter().any(|v| *v != 0.0))
        .collect();
    assert_eq!(content.len(), 32777);
    assert_eq!(
        stats.samples.len() / 2 - content.len(),
        end.silent_frames as usize
    );
    let gain = 10.0_f64.powf(requested / 20.0);
    let mut residual = 0.0_f64;
    for frame in 1200..32777 {
        for ch in 0..2 {
            let expected = (f64::from(reference[frame][ch]) * gain).clamp(-1.0, 1.0);
            let actual = content[frame][ch];
            residual = residual.max((actual - expected).abs());
            assert!(
                (actual - expected).abs() <= 3e-6,
                "header/host once-only mismatch frame={frame} ch={ch} actual={actual} expected={expected}"
            );
        }
    }
    println!(
        "  native content=32777 physical_silence={} starvation={} padding={} settled_max_residual={residual}",
        end.silent_frames, end.starvation_frames, end.padding_frames
    );
    drop(stats);
    close(&mut o);
    println!(
        "CASE opus {name} {target:?} {mode:?}: scheme={scheme:?} raw={raw} requested={requested} header=1536 frames=32777 Applied exact"
    );
}
fn wave(path: &Path, kind: u8, mask: u32, frames: u32) {
    let channels = mask.count_ones() as u16;
    let bits = if kind == 2 { 64u16 } else { 32u16 };
    let align = channels * (bits / 8);
    let mut b = b"RIFF\0\0\0\0WAVEfmt \x28\0\0\0".to_vec();
    b.extend(65534u16.to_le_bytes());
    b.extend(channels.to_le_bytes());
    b.extend(48000u32.to_le_bytes());
    b.extend((48000 * u32::from(align)).to_le_bytes());
    b.extend(align.to_le_bytes());
    b.extend(bits.to_le_bytes());
    b.extend(22u16.to_le_bytes());
    b.extend(bits.to_le_bytes());
    b.extend(mask.to_le_bytes());
    b.extend(if kind == 0 { 1u32 } else { 3u32 }.to_le_bytes());
    b.extend(b"\0\0\x10\0\x80\0\0\xaa\0\x38\x9b\x71");
    b.extend(b"data");
    b.extend((frames * u32::from(align)).to_le_bytes());
    for _ in 0..frames {
        for ch in 0..channels {
            let v = (f64::from(ch) + 1.0) / 32.0;
            if kind == 0 {
                b.extend(((v * 2147483648.0) as i32).to_le_bytes());
            } else if kind == 1 {
                b.extend((v as f32).to_le_bytes());
            } else {
                b.extend(v.to_le_bytes());
            }
        }
    }
    let size = b.len() as u32 - 8;
    b[4..8].copy_from_slice(&size.to_le_bytes());
    std::fs::write(path, b).unwrap();
}
fn layout(kind: u8, inserted: bool) {
    let sandbox = Sandbox::new("eq-composed-layout");
    let mut d = document(c::TargetLoudness::Minus18Lufs, c::ReplayGainMode::Disabled);
    let id = d.active_profile_id;
    d = d
        .apply_action(&c::ProfileAction::AddPoint { profile: id })
        .unwrap();
    let point = d.active_profile().unwrap().points.as_slice()[0].id;
    d = d
        .apply_action(&c::ProfileAction::SetPoint {
            profile: id,
            point,
            field: c::PointField::Gain,
            value: -3.0,
        })
        .unwrap();
    d = d
        .apply_action(&c::ProfileAction::SetEqEnabled {
            profile: id,
            enabled: true,
        })
        .unwrap();
    let mut o = owner(&sandbox, d);
    let path = sandbox.paths.root().join("typed-six.wav");
    wave(&path, kind, 0x3f, 4096);
    let source = imported(&o, &path);
    let trace = Arc::new(output::Trace::default());
    trace.buffer_frames.store(512, Ordering::Release);
    if inserted {
        trace.target_mask.store(0x63f, Ordering::Release);
    }
    start(
        &mut o,
        &source,
        &trace,
        if kind == 2 { 64 } else { 32 },
        6,
        4096,
    );
    let mut applied = None;
    until(|| {
        let s = tick(&mut o);
        assert!(s.failure.is_none(), "{s:?}; {}", o.view.eq.audio_message);
        if let Some(a) = o.view.eq.gains.applied() {
            applied = Some(a.clone());
            true
        } else {
            false
        }
    });
    let applied = applied.unwrap();
    assert!(applied.matches_applied(o.view.eq.applied.as_ref().unwrap()));
    assert_eq!(
        applied.key().precision,
        if kind != 1 {
            pcm::Precision::F64
        } else {
            pcm::Precision::F32
        }
    );
    let mut end = None;
    until(|| {
        let s = tick(&mut o);
        assert!(s.failure.is_none(), "{s:?}");
        if s.state == DeviceState::Ended && !o.playback.as_ref().unwrap().eq_lifecycle_pending() {
            end = Some(s);
            true
        } else {
            false
        }
    });
    let end = end.unwrap();
    assert_eq!(
        (end.played_position_frames, end.submitted_content_frames),
        (4096, 4096)
    );
    let src = pcm::Layout::from_mask(0x3f).unwrap();
    let dst = applied.key().layout;
    assert_eq!(dst.mask(), if inserted { 0x63f } else { 0x3f });
    let sessions = trace.sessions.lock().unwrap();
    let stats = sessions[0].lock().unwrap();
    let channels = dst.channels();
    for (i, speaker) in dst.speakers().iter().enumerate() {
        if src.index(*speaker).is_none() {
            assert!(
                stats
                    .samples
                    .chunks_exact(channels)
                    .all(|f| f[i].to_bits() == 0),
                "inserted channel must stay exact zero"
            );
        }
    }
    let lfe = dst.index(pcm::Speaker::Lfe).unwrap();
    let expected = 0.125 * 10.0_f64.powf(-4.0 / 20.0);
    for f in stats.samples.chunks_exact(channels).skip(1600).take(64) {
        assert!(
            (f[lfe] - expected).abs() < 1e-7,
            "LFE/global once-only failure {} vs {expected}",
            f[lfe]
        );
    }
    assert!(stats.closed);
    drop(stats);
    drop(sessions);
    close(&mut o);
    println!(
        "CASE layout native={kind} inserted={inserted}: 4096 exact content/consumed frames, typed precision, LFE/global and inserted zeros PASS"
    );
}
fn source_accounting() {
    let sandbox = Sandbox::new("eq-composed-source-accounting");
    let mut d = document(c::TargetLoudness::Minus18Lufs, c::ReplayGainMode::Disabled);
    let id = d.active_profile_id;
    for _ in 0..32 {
        d = d
            .apply_action(&c::ProfileAction::AddPoint { profile: id })
            .unwrap();
    }
    d = d
        .apply_action(&c::ProfileAction::SetEqEnabled {
            profile: id,
            enabled: true,
        })
        .unwrap();
    let points = d.active_profile().unwrap().points.as_slice().to_vec();
    for (i, point) in points.iter().enumerate() {
        d = d
            .apply_action(&c::ProfileAction::SetPoint {
                profile: id,
                point: point.id,
                field: c::PointField::Frequency,
                value: 30.0 * 1.21f64.powi(i as i32),
            })
            .unwrap();
        d = d
            .apply_action(&c::ProfileAction::SetPoint {
                profile: id,
                point: point.id,
                field: c::PointField::Gain,
                value: -0.25,
            })
            .unwrap();
    }
    let mut o = owner(&sandbox, d);
    let a = sandbox.paths.root().join("source-a.wav");
    let b = sandbox.paths.root().join("source-b.wav");
    wave(&a, 2, 0x63f, 16384);
    wave(&b, 2, 0x63f, 8192);
    let a = imported_track(&o, &a, 1);
    let b = imported_track(&o, &b, 2);
    let trace = Arc::new(output::Trace::default());
    trace.buffer_frames.store(512, Ordering::Release);
    start_mode(&mut o, &a, &trace, 64, 8, 16384, true);
    until(|| {
        let s = tick(&mut o);
        assert!(s.failure.is_none(), "{s:?}; {}", o.view.eq.audio_message);
        o.view.eq.gains.applied().is_some() && o.playback.as_ref().unwrap().needs_successor()
    });
    let a_key = o.view.eq.gains.applied().unwrap().key().clone();
    let b_session = o
        .playback
        .as_ref()
        .unwrap()
        .queue_successor(Some(&b), 1, 1)
        .unwrap()
        .unwrap();
    let mut sent_end = false;
    until(|| {
        let s = tick(&mut o);
        assert!(s.failure.is_none(), "{s:?}; {}", o.view.eq.audio_message);
        if s.source_session == b_session
            && !sent_end
            && o.playback.as_ref().unwrap().needs_successor()
        {
            o.playback
                .as_ref()
                .unwrap()
                .queue_successor(None, 1, 1)
                .unwrap();
            sent_end = true;
        }
        s.state == DeviceState::Ended && !o.playback.as_ref().unwrap().eq_lifecycle_pending()
    });
    let end = tick(&mut o);
    assert!(sent_end);
    assert_eq!(end.source_session, b_session);
    assert_eq!(end.played_position_frames, 8192);
    assert_eq!(end.submitted_content_frames, 24576);
    let applied = o.view.eq.gains.applied().unwrap();
    assert_ne!(applied.key().identity, a_key.identity);
    assert_eq!(
        applied.key().source,
        c::SourceVersion::from_facts(&b.technical).unwrap()
    );
    assert!(applied.matches_applied(o.view.eq.applied.as_ref().unwrap()));
    close(&mut o);
    println!(
        "CASE source-accounting: real SQL/provider/Ready A->B;32 bands;7.1/f64; original profile/source worker; 24576 exact content, B8192 consumed PASS"
    );
}
fn opus_successor(root: &Path, target: c::TargetLoudness) {
    let sandbox = Sandbox::new("eq-composed-opus-successor");
    let mut o = owner(
        &sandbox,
        document(target, c::ReplayGainMode::TrackFallbackAlbum),
    );
    let a = imported_track(&o, &root.join("stereo-q1536-both.ogg"), 1);
    let b = imported_track(&o, &root.join("scope-first.ogg"), 2);
    let trace = Arc::new(output::Trace::default());
    trace.buffer_frames.store(512, Ordering::Release);
    start_mode(&mut o, &a, &trace, 32, 2, 32777, true);
    until(|| {
        let s = tick(&mut o);
        assert!(s.failure.is_none(), "{s:?}");
        o.view.eq.gains.applied().is_some() && o.playback.as_ref().unwrap().needs_successor()
    });
    assert_eq!(
        o.view
            .eq
            .gains
            .applied()
            .unwrap()
            .facts()
            .selection()
            .selected
            .unwrap()
            .scheme,
        c::GainScheme::R128
    );
    let b_session = o
        .playback
        .as_ref()
        .unwrap()
        .queue_successor(Some(&b), 1, 1)
        .unwrap()
        .unwrap();
    let mut finished = false;
    until(|| {
        let s = tick(&mut o);
        assert!(s.failure.is_none(), "{s:?}; {}", o.view.eq.audio_message);
        if s.source_session == b_session
            && !finished
            && o.playback.as_ref().unwrap().needs_successor()
        {
            o.playback
                .as_ref()
                .unwrap()
                .queue_successor(None, 1, 1)
                .unwrap();
            finished = true;
        }
        s.state == DeviceState::Ended && !o.playback.as_ref().unwrap().eq_lifecycle_pending()
    });
    let end = tick(&mut o);
    assert_eq!(
        (end.submitted_content_frames, end.played_position_frames),
        (65554, 32777)
    );
    let gain = o.view.eq.gains.applied().unwrap();
    let facts = gain.facts();
    let selection = facts.selection();
    let selected = selection.selected.unwrap();
    assert_eq!(selected.scheme, c::GainScheme::ClassicReplayGain);
    assert_eq!(selected.scope, c::GainScope::Track);
    assert_eq!(selected.raw_db, -7.0);
    let requested = if target == c::TargetLoudness::Minus18Lufs {
        -5.0
    } else {
        -10.0
    };
    assert_eq!(selection.requested_db, requested);
    assert_eq!(facts.numerical().requested_db, requested);
    assert_eq!(facts.header(), &EqHeaderGainStatus::Qualified { q78: 1536 });
    assert_eq!(
        gain.key().source,
        c::SourceVersion::from_facts(&b.technical).unwrap()
    );
    assert!(gain.matches_applied(o.view.eq.applied.as_ref().unwrap()));
    let reference = std::fs::read(root.join("scope-first.pcm")).unwrap();
    let sessions = trace.sessions.lock().unwrap();
    let stats = sessions[0].lock().unwrap();
    let content: Vec<_> = stats
        .samples
        .chunks_exact(2)
        .filter(|f| f.iter().any(|v| *v != 0.0))
        .collect();
    assert_eq!(content.len(), 65554);
    let mut residual = 0.0f64;
    for frame in 1200..32777 {
        for ch in 0..2 {
            let n = (frame * 2 + ch) * 4;
            let native = f32::from_le_bytes(reference[n..n + 4].try_into().unwrap());
            let expected = (f64::from(native) * 10.0f64.powf(requested / 20.0)).clamp(-1.0, 1.0);
            residual = residual.max((content[32777 + frame][ch] - expected).abs());
        }
    }
    assert!(
        residual < 3e-6,
        "B header/host once-only residual {residual}"
    );
    drop(stats);
    drop(sessions);
    close(&mut o);
    println!(
        "CASE Opus automatic B {target:?}: own classic Track/raw-7, requested{requested}, header1536, exact B source/key/span/native Applied,65554 content/B32777 consumed, settled residual{residual} PASS"
    );
}
fn terminal(case: &str) {
    let sandbox = Sandbox::new("eq-composed-terminal");
    let mut o = owner(
        &sandbox,
        document(c::TargetLoudness::Minus18Lufs, c::ReplayGainMode::Disabled),
    );
    let a = sandbox.paths.root().join("terminal-a.wav");
    wave(&a, 2, 3, 16384);
    let source = imported(&o, &a);
    let replacement = if case == "replace" {
        let path = sandbox.paths.root().join("terminal-b.wav");
        wave(&path, 2, 3, 8192);
        Some(imported_track(&o, &path, 2))
    } else {
        None
    };
    let trace = Arc::new(output::Trace::default());
    let _release = output::Release(trace.clone());
    if case == "replace" {
        trace.hold.store(true, Ordering::Release);
    }
    trace.buffer_frames.store(512, Ordering::Release);
    if case == "first-write" {
        trace.fail_first_write.store(true, Ordering::Release);
    }
    start(&mut o, &source, &trace, 64, 2, 16384);
    if case == "first-write" {
        until(|| tick(&mut o).failure.is_some());
        assert!(o.view.eq.gains.applied().is_none());
        assert_eq!(trace.injected_write_failures.load(Ordering::Acquire), 1);
        let sessions = trace.sessions.lock().unwrap();
        let stats = sessions[0].lock().unwrap();
        assert!(stats.samples.is_empty());
        assert_eq!(stats.starts, 0);
        drop(stats);
        drop(sessions);
    } else {
        until(|| {
            let s = tick(&mut o);
            assert!(s.failure.is_none(), "{s:?}");
            o.view.eq.gains.applied().is_some()
        });
        let prior_gain = o.view.eq.gains.applied().unwrap().clone();
        let prior_profile = o.view.eq.applied.as_ref().unwrap().clone();
        let old = prior_gain.key().clone();
        match case {
            "stop" => {
                o.playback.as_mut().unwrap().stop().unwrap();
                until(|| tick(&mut o).state == DeviceState::Stopped);
            }
            "pause-resume" => {
                o.playback.as_mut().unwrap().pause().unwrap();
                until(|| tick(&mut o).state == DeviceState::Paused);
                let consumed = tick(&mut o).played_position_frames;
                o.eq_composition_capture();
                o.playback.as_mut().unwrap().resume().unwrap();
                until(|| {
                    let s = tick(&mut o);
                    assert!(s.failure.is_none(), "{s:?}");
                    o.view
                        .eq
                        .gains
                        .applied()
                        .is_some_and(|a| a.key().identity.output_epoch != old.identity.output_epoch)
                });
                assert!(tick(&mut o).played_position_frames >= consumed);
            }
            "seek" => {
                o.eq_composition_capture();
                o.playback.as_mut().unwrap().seek(4096).unwrap();
                until(|| {
                    let s = tick(&mut o);
                    assert!(s.failure.is_none(), "{s:?}");
                    o.view
                        .eq
                        .gains
                        .applied()
                        .is_some_and(|a| a.key().identity.output_epoch != old.identity.output_epoch)
                });
                until(|| tick(&mut o).played_position_frames >= 4096);
            }
            "replace" => {
                let b = replacement.as_ref().unwrap();
                // This is the precise old fixture mistake: new technical probing
                // cannot qualify an unseen import while this provider is active.
                let unseen = sandbox.paths.root().join("unseen-while-a-active.wav");
                wave(&unseen, 2, 3, 4096);
                let request = o.library.try_import(&unseen).unwrap();
                until_stage("Expected active-provider TechnicalBusy", || {
                    let p = o.library.import_progress();
                    p.request_id == request && p.finished()
                });
                let progress = o.library.import_progress();
                assert_eq!(
                    progress.last_issue,
                    crate::import::ImportIssue::TechnicalBusy
                );
                assert!(!progress.completion_fence);
                assert_eq!((progress.parsed, progress.committed), (0, 0));
                println!(
                    "REPLACE expected active-provider probe result={progress:?}; B was already proved before Play"
                );
                assert!(
                    o.view
                        .eq
                        .gains
                        .applied()
                        .unwrap()
                        .matches_applied(o.view.eq.applied.as_ref().unwrap())
                );
                assert_eq!(trace.active.load(Ordering::Acquire), 1);
                trace.release.store(true, Ordering::Release);
                // Match actual Application replacement: retire old original
                // output and its lifecycle lane before a fresh explicit start.
                println!("REPLACE old output retirement begins");
                close(&mut o);
                println!("REPLACE old output joined; fresh explicit start begins");
                assert_eq!(trace.active.load(Ordering::Acquire), 0);
                {
                    let sessions = trace.sessions.lock().unwrap();
                    assert_eq!(sessions.len(), 1);
                    assert!(sessions[0].lock().unwrap().closed);
                }
                start(&mut o, b, &trace, 64, 2, 8192);
                println!("REPLACE new output admitted");
                until(|| {
                    let s = tick(&mut o);
                    assert!(s.failure.is_none(), "{s:?}; {}", o.view.eq.audio_message);
                    o.view.eq.gains.applied().is_some_and(|a| {
                        a.key().source == c::SourceVersion::from_facts(&b.technical).unwrap()
                    })
                });
                let applied = o.view.eq.gains.applied().unwrap();
                assert!(applied.matches_applied(o.view.eq.applied.as_ref().unwrap()));
                assert!(applied.accepted_span().unwrap().matches(applied.key()));
                assert_ne!(applied.key().identity, old.identity);
                println!(
                    "REPLACE actual B Applied identity={:?} span={:?}",
                    applied.key().identity,
                    applied.accepted_span()
                );
                until_stage("Replacement B exact EOF/consumption", || {
                    let s = tick(&mut o);
                    assert!(s.failure.is_none(), "{s:?}");
                    s.state == DeviceState::Ended
                        && !o.playback.as_ref().unwrap().eq_lifecycle_pending()
                });
                let end = tick(&mut o);
                assert_eq!(
                    (end.submitted_content_frames, end.played_position_frames),
                    (8192, 8192)
                );
                {
                    let sessions = trace.sessions.lock().unwrap();
                    assert_eq!(sessions.len(), 2);
                    assert!(sessions.iter().all(|s| s.lock().unwrap().closed));
                    assert_eq!(sessions[0].lock().unwrap().starts, 1);
                    assert_eq!(sessions[1].lock().unwrap().starts, 1);
                }
                println!(
                    "REPLACE actual B8192 content/consumed; old output closed before new open; separate native Applied PASS"
                );
            }
            "write" | "clock" | "loss" => {
                if case == "write" {
                    trace.fail_write_after.store(1, Ordering::Release);
                }
                if case == "clock" {
                    trace.fail_clock_after.store(1, Ordering::Release);
                }
                if case == "loss" {
                    trace.notification_after.store(1, Ordering::Release);
                }
                until(|| tick(&mut o).failure.is_some());
                assert_eq!(o.view.eq.gains.applied().unwrap().key(), &old);
                assert!(Arc::ptr_eq(o.view.eq.gains.applied().unwrap(), &prior_gain));
                assert!(Arc::ptr_eq(
                    o.view.eq.applied.as_ref().unwrap(),
                    &prior_profile
                ));
                assert!(prior_gain.matches_applied(&prior_profile));
                match case {
                    "write" => assert_eq!(trace.injected_write_failures.load(Ordering::Acquire), 1),
                    "clock" => assert!(trace.injected_clock_failures.load(Ordering::Acquire) >= 1),
                    "loss" => assert_eq!(trace.injected_notifications.load(Ordering::Acquire), 1),
                    _ => unreachable!(),
                }
                println!(
                    "FAILURE {case}: actual cause {:?}; known accepted span {:?} retained independently of consumption",
                    tick(&mut o).failure,
                    prior_gain.accepted_span()
                );
            }
            "close" => {}
            _ => panic!("Unknown terminal case"),
        }
    }
    if case == "clock" {
        close_after_clock_failure(&mut o);
    } else {
        close(&mut o);
    }
    assert_eq!(trace.active.load(Ordering::Acquire), 0);
    if case != "replace" {
        let sessions = trace.sessions.lock().unwrap();
        assert_eq!(sessions.len(), 1);
    }

    assert!(
        trace
            .sessions
            .lock()
            .unwrap()
            .iter()
            .all(|s| s.lock().unwrap().closed)
    );
    if case == "clock" {
        println!(
            "CASE terminal clock: original output joined/closed; final clock/source retirement proof unsafe and known Applied retained; fresh playback refused PASS"
        );
    } else {
        println!(
            "CASE terminal {case}: real provider/I/original output retirement; no relabelled native Applied; original close PASS"
        );
    }
}
fn admitted_volume(o: &mut Owner, app: &Application, target: f64) -> u64 {
    let sequence = app.try_gain(target).unwrap();
    let (_, command) = o.shared.commands.lock().unwrap().pop_front().unwrap();
    assert!(
        matches!(&command,Command::AdmittedGain{gain,sequence:s} if *gain==target && *s==sequence)
    );
    o.command(command);
    assert_eq!(o.view.gain_processed, sequence);
    assert_eq!(o.view.gain, target);
    sequence
}
fn no_change_action(o: &Owner) -> c::ProfileAction {
    c::ProfileAction::SetPreamp {
        profile: o.view.eq.saved.active_profile_id,
        branch: c::PreampBranch::WithoutGain,
        value: o.view.eq.saved.active_profile().unwrap().preamp_without_db,
    }
}
fn volume_composition() {
    let sandbox = Sandbox::new("eq-composed-volume");
    let mut o = owner(
        &sandbox,
        document(c::TargetLoudness::Minus18Lufs, c::ReplayGainMode::Disabled),
    );
    let path = sandbox.paths.root().join("volume.wav");
    wave(&path, 2, 3, 16384);
    let source = imported(&o, &path);
    let trace = Arc::new(output::Trace::default());
    trace.buffer_frames.store(512, Ordering::Release);
    start(&mut o, &source, &trace, 64, 2, 16384);
    until(|| {
        let s = tick(&mut o);
        assert!(s.failure.is_none(), "{s:?}");
        o.view.eq.gains.applied().is_some()
    });
    let prior = o.view.eq.gains.applied().unwrap().clone();
    let old_token = prior.key().token;
    let app = Application {
        shared: o.shared.clone(),
        owner: std::sync::Mutex::new((None, false)),
    };
    // Two actual NoChange results remain unobserved. The original active bank
    // still owns its preparation token: these are three real ledger owners.
    let noop = no_change_action(&o);
    let revision = o.view.eq.saved.revision;
    let n1 = app.try_eq_action(noop.clone(), revision).unwrap();
    let n2 = app.try_eq_action(noop, revision).unwrap();
    tick(&mut o);
    for token in [n1, n2] {
        assert!(
            o.view
                .eq
                .operations
                .iter()
                .flatten()
                .any(|s| s.token == token && s.phase == EqOperationPhase::NoChange)
        );
    }
    assert!(
        o.view
            .eq
            .operations
            .iter()
            .flatten()
            .any(|s| s.token == old_token && s.owners_pending)
    );
    assert_eq!(o.view.eq.operations.iter().flatten().count(), 3);
    let gate = o.eq_composition_compiler_gate();
    let hold = gate.arm();
    let token = app
        .try_eq_action(
            c::ProfileAction::SetPreamp {
                profile: o.view.eq.saved.active_profile_id,
                branch: c::PreampBranch::WithoutGain,
                value: c::PreampDb::new(-10.0).unwrap(),
            },
            revision,
        )
        .unwrap();
    assert_eq!(
        app.try_eq_action(no_change_action(&o), revision),
        Err(CommandAdmission::Full)
    );
    let sequence = admitted_volume(&mut o, &app, 0.25);
    until(|| {
        let s = tick(&mut o);
        assert!(s.failure.is_none(), "{s:?}");
        gate.reached.load(Ordering::Acquire)
    });
    assert_eq!(o.view.eq.operations.iter().flatten().count(), 4);
    assert!(
        o.view
            .eq
            .operations
            .iter()
            .flatten()
            .any(|s| s.token == token && s.phase == EqOperationPhase::Saved && s.owners_pending)
    );
    assert_eq!(
        app.try_eq_action(no_change_action(&o), o.view.eq.saved.revision),
        Err(CommandAdmission::Full)
    );
    until(|| {
        let s = tick(&mut o);
        assert!(s.failure.is_none(), "{s:?}");
        o.view
            .eq
            .output
            .accepted
            .is_some_and(|r| Some(r.revision) == o.view.eq.output.submitted_revision)
            && o.view.eq.output.desired_volume_sequence == sequence
    });
    let end = o.view.eq.output.accepted.unwrap().span.span.end().unwrap();
    until(|| tick(&mut o).submitted_content_frames > end + 512);
    assert!(Arc::ptr_eq(o.view.eq.gains.applied().unwrap(), &prior));
    assert_eq!(o.view.eq.latest_token, Some(token));
    assert_eq!(o.view.eq.operations.iter().flatten().count(), 4);
    {
        let sessions = trace.sessions.lock().unwrap();
        let stats = sessions[0].lock().unwrap();
        let expected = (1.0 / 32.0) * 10.0f64.powf(-4.0 / 20.0) * 0.25;
        for f in stats.samples.chunks_exact(2).rev().take(64) {
            assert!(
                (f[0] - expected).abs() < 1e-10,
                "old bank/output once {} vs {expected}",
                f[0]
            );
        }
    }
    println!(
        "VOLUME quarter accepted with actual four slots full, original active compiler hold, old Applied independent, fifth Full; no output DSP token"
    );
    drop(hold);
    until(|| {
        let s = tick(&mut o);
        assert!(s.failure.is_none(), "{s:?}");
        o.view
            .eq
            .gains
            .applied()
            .is_some_and(|a| a.key().token == token)
    });
    let applied = o.view.eq.gains.applied().unwrap().clone();
    assert!(applied.matches_applied(o.view.eq.applied.as_ref().unwrap()));
    let end = applied.accepted_span().unwrap().span.end().unwrap();
    until(|| tick(&mut o).submitted_content_frames > end + 512);
    {
        let sessions = trace.sessions.lock().unwrap();
        let stats = sessions[0].lock().unwrap();
        let expected = (1.0 / 32.0) * 10.0f64.powf(-10.0 / 20.0) * 0.25;
        for f in stats.samples.chunks_exact(2).rev().take(64) {
            assert!(
                (f[0] - expected).abs() < 1e-10,
                "new bank/output once {} vs {expected}",
                f[0]
            );
        }
    }
    // Old render retirement released only its own original token. Fill that
    // one slot through a real NoChange admission before publishing mute.
    tick(&mut o);
    assert_eq!(o.view.eq.operations.iter().flatten().count(), 3);
    let n3 = app
        .try_eq_action(no_change_action(&o), o.view.eq.saved.revision)
        .unwrap();
    tick(&mut o);
    assert_eq!(o.view.eq.operations.iter().flatten().count(), 4);
    assert_eq!(
        app.try_eq_action(no_change_action(&o), o.view.eq.saved.revision),
        Err(CommandAdmission::Full)
    );
    let sequence = admitted_volume(&mut o, &app, 0.0);
    until(|| {
        let s = tick(&mut o);
        assert!(s.failure.is_none(), "{s:?}");
        o.view
            .eq
            .output
            .accepted
            .is_some_and(|r| Some(r.revision) == o.view.eq.output.submitted_revision)
            && o.view.eq.output.desired_volume_sequence == sequence
    });
    let end = o.view.eq.output.accepted.unwrap().span.span.end().unwrap();
    until(|| tick(&mut o).submitted_content_frames > end + 512);
    {
        let sessions = trace.sessions.lock().unwrap();
        let stats = sessions[0].lock().unwrap();
        assert!(
            stats
                .samples
                .iter()
                .rev()
                .take(128)
                .all(|v| v.to_bits() == 0)
        );
    }
    assert!(Arc::ptr_eq(o.view.eq.gains.applied().unwrap(), &applied));
    assert_eq!(o.view.eq.latest_token, Some(n3));
    assert_eq!(o.view.eq.operations.iter().flatten().count(), 4);
    println!(
        "VOLUME new profile native Applied/scalar once, exact mute while four slots full, fifth Full and no new output DSP token PASS"
    );
    let accepted = o.view.eq.output.accepted;
    close(&mut o);
    assert_eq!(o.view.eq.output.accepted, accepted);
    for t in [n1, n2, token, n3] {
        let result = app.try_take_eq_result(t).unwrap().unwrap();
        assert!(!result.owners_pending);
        assert_eq!(
            result.phase,
            if t == token {
                EqOperationPhase::Saved
            } else {
                EqOperationPhase::NoChange
            }
        );
    }
    // No playback facade remains after actual close. Project the real EQ
    // ledger without asking for a nonexistent fresh audio snapshot.
    o.eq_composition_tick();
    assert!(o.playback.is_none() && o.retiring.is_none());
    assert!(o.view.eq.operations.iter().all(Option::is_none));
    assert_eq!(trace.active.load(Ordering::Acquire), 0);
    drop(app);
    println!(
        "CASE concurrent-volume: public admitted gain/profile Saved, actual four-slot Full fences, old/new scalars once, exact mute content, canonical native receipts and original retirement PASS"
    );
}

pub(crate) fn run() {
    let root = std::path::PathBuf::from(
        std::env::var_os("KOUPHONIC_EQ_COMPOSITION_FIXTURES")
            .expect("Explicit synthetic fixture root"),
    );
    assert!(
        root.is_absolute()
            && root.starts_with(Path::new(env!("CARGO_MANIFEST_DIR")).join("dev/artifacts"))
    );
    let mode = std::env::args()
        .find(|a| a.starts_with("--cases="))
        .unwrap_or("--cases=all".into());
    if let Some(case) = mode.strip_prefix("--cases=remaining-") {
        if case == "volume" {
            volume_composition();
        } else {
            assert!(["close", "first-write", "write", "clock", "loss"].contains(&case));
            terminal(case);
        }
        println!("CLOSED_REMAINING_PASS case={case}");
        return;
    }
    if mode == "--cases=opus-b" {
        for target in [
            c::TargetLoudness::Minus18Lufs,
            c::TargetLoudness::Minus23Lufs,
        ] {
            opus_successor(&root, target);
        }
        println!("CLOSED_OPUS_B_PASS cases=2");
        return;
    }
    if mode == "--cases=terminal-tail" {
        for case in ["replace", "close", "first-write", "write", "clock", "loss"] {
            terminal(case);
        }
        volume_composition();
        println!("CLOSED_TERMINAL_TAIL_PASS cases=7");
        return;
    }
    if mode == "--cases=replace" {
        terminal("replace");
        return;
    }
    if mode == "--cases=terminal" {
        for case in [
            "stop",
            "pause-resume",
            "seek",
            "replace",
            "close",
            "first-write",
            "write",
            "clock",
            "loss",
        ] {
            terminal(case);
        }
        volume_composition();
        println!("CLOSED_TERMINAL_PASS cases=10; deterministic endpoint only");
        return;
    }
    if mode == "--cases=maximum" {
        Owner::eq_composition_accounting_begin();
        let maximum = std::thread::Builder::new()
            .name("eq-i-accounting-setup".into())
            .spawn(Owner::eq_composition_accounting_maximum)
            .unwrap()
            .join()
            .unwrap();
        let worker = Owner::eq_composition_accounting_report();
        std::fs::write(
            "i-maximum-accounting.json",
            serde_json::to_vec_pretty(&serde_json::json!({"maximum":maximum,"worker":worker}))
                .unwrap(),
        )
        .unwrap();
        println!(
            "CLOSED_MAXIMUM_PASS actual 3 descriptor/3 pair/4 operation/8x32 document; original workers joined"
        );
        return;
    }
    if mode == "--cases=accounting" {
        Owner::eq_composition_accounting_begin();
        source_accounting();
        let report = Owner::eq_composition_accounting_report();
        assert!(
            report["records"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["branch"] == "source_exchange")
        );
        std::fs::write(
            "i-worker-accounting.json",
            serde_json::to_vec_pretty(&report).unwrap(),
        )
        .unwrap();
        println!("CLOSED_ACCOUNTING_PASS original workers joined; no production admission");
        return;
    }
    if mode != "--cases=layout" {
        for (target, correction) in [
            (c::TargetLoudness::Minus18Lufs, 5.0),
            (c::TargetLoudness::Minus23Lufs, 0.0),
        ] {
            opus(
                &root,
                "stereo-q1536-both",
                target,
                c::ReplayGainMode::Track,
                Some(c::GainScheme::R128),
                -10.0,
                -8.0 + correction,
            );
            opus(
                &root,
                "stereo-q1536-classic",
                target,
                c::ReplayGainMode::TrackFallbackAlbum,
                Some(c::GainScheme::ClassicReplayGain),
                -10.0,
                -13.0 + correction,
            );
            opus(
                &root,
                "stereo-q1536-both",
                target,
                c::ReplayGainMode::Disabled,
                None,
                0.0,
                -4.0,
            );
            opus(
                &root,
                "scope-first",
                target,
                c::ReplayGainMode::TrackFallbackAlbum,
                Some(c::GainScheme::ClassicReplayGain),
                -7.0,
                -10.0 + correction,
            );
            opus(
                &root,
                "valid-zero",
                target,
                c::ReplayGainMode::Track,
                Some(c::GainScheme::R128),
                0.0,
                2.0 + correction,
            );
            opus(
                &root,
                "stereo-q1536-none",
                target,
                c::ReplayGainMode::Track,
                None,
                0.0,
                -4.0,
            );
        }
    }
    for kind in 0..3 {
        for inserted in [false, true] {
            layout(kind, inserted);
        }
    }
    println!(
        "CLOSED_COMPOSITION_PASS opus_cases=12 (or prior retained run in layout mode), layout_cases=6; production gate unchanged; deterministic endpoint only"
    );
}
