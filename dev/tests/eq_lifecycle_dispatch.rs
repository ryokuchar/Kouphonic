//! Actual R producer + I owner consumer, generated media and deterministic output.
use super::*;
use crate::playback::device::{DeviceState, EndpointPolicy, EqPlaybackEventKind};
use crate::{
    pcm, playback, settings,
    worker::{LibraryResult, LibrarySource},
};
#[path = "support/application_live_output.rs"]
mod output;

fn wave(path: &std::path::Path, frames: u32) {
    let mut bytes = b"RIFF".to_vec();
    bytes.extend((36 + frames * 16).to_le_bytes());
    bytes.extend(b"WAVEfmt ");
    bytes.extend(16u32.to_le_bytes());
    bytes.extend(3u16.to_le_bytes());
    bytes.extend(2u16.to_le_bytes());
    bytes.extend(48000u32.to_le_bytes());
    bytes.extend(768000u32.to_le_bytes());
    bytes.extend(16u16.to_le_bytes());
    bytes.extend(64u16.to_le_bytes());
    bytes.extend(b"data");
    bytes.extend((frames * 16).to_le_bytes());
    for sample in 0..frames * 2 {
        bytes.extend(((f64::from(sample % 997) / 1024.0 - 0.25) * 0.1).to_le_bytes());
    }
    std::fs::write(path, bytes).unwrap();
}
fn imported(owner: &Owner, sandbox: &Sandbox, track: i64, frames: u32) -> LibrarySource {
    let path = sandbox.paths.root().join(format!("generated-{track}.wav"));
    wave(&path, frames);
    let request = owner.library.try_import(&path).unwrap();
    wait(|| {
        let p = owner.library.import_progress();
        p.request_id == request && p.finished() && p.completion_fence
    });
    owner
        .library
        .try_source(crate::query::TrackId::new(track).unwrap(), 31)
        .unwrap();
    let mut result = None;
    wait(|| {
        if let Some(LibraryResult::Source {
            request_id: 31,
            source,
            ..
        }) = owner.library.try_result()
        {
            result = source;
        }
        result.is_some()
    });
    result.unwrap()
}
fn player(owner: &Owner, trace: &Arc<output::Trace>) -> DevicePlayback {
    let sink = trace.clone();
    let player = DevicePlayback::with_output_factory(
        owner.audio_engine.handle(),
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
    player
}
fn play(owner: &mut Owner, source: &LibrarySource, frames: u64) -> u64 {
    owner
        .playback
        .as_mut()
        .unwrap()
        .play_source(
            source,
            crate::playback::decoder::DecoderFormat {
                sample_rate: 48000,
                channels: 2,
                bits_per_sample: 64,
                total_frames: frames,
            },
            owner.library.database_generation(),
            1,
        )
        .unwrap()
}
fn tick(owner: &mut Owner) -> crate::playback::device::DeviceSnapshot {
    let snapshot = owner.refresh_playback_snapshot().unwrap();
    assert!(
        snapshot.failure.is_none(),
        "{snapshot:?}; {}; detail={:?}",
        owner.view.eq.audio_message,
        owner.playback.as_ref().unwrap().failure_detail()
    );
    assert!(
        owner
            .playback
            .as_ref()
            .unwrap()
            .eq_lifecycle_error()
            .is_none()
    );
    snapshot
}

fn capture_startup(owner: &mut Owner) -> activation::ExplicitSetup {
    let setup = owner
        .eq_explicit_startup_setup_with(Some(QualifiedStartupAdmission(())))
        .unwrap()
        .unwrap();
    setup.capture(owner.playback.as_ref().unwrap()).unwrap();
    setup
}
// Hold the real general-processing publication, not its obsolete legacy slot.
// Compilation and lifecycle dispatch continue while native submission is fenced.
fn hold_publication(owner: &mut Owner) -> Arc<crate::application::startup_probe::Scenario> {
    let scenario = crate::application::startup_probe::Scenario::new(false);
    scenario.hold_publication.store(true, Ordering::Release);
    owner.eq_runtime.compiler.startup_scenario = Some(scenario.clone());
    scenario
}
fn prepared_key(owner: &Owner) -> Option<&c::DspKey> {
    let runtime = &owner.eq_runtime.compiler;
    let key = runtime.general.prepared_key().or_else(|| {
        runtime.ready.as_ref().map(|candidate| &candidate.key)
    })?;
    assert_eq!(owner.view.eq.coefficients.candidate.as_ref().unwrap().key(), key);
    Some(key)
}
fn diagnostic(owner: &Owner) {
    let r = &owner.eq_runtime.compiler;
    eprintln!("dispatch diagnostic: dsp={:?}; message={}; legacy={:?}; contexts={:?}; paused={:?}; jobs={}; general owners={} pending={}; lane={:?}",
        owner.view.eq.dsp, owner.view.eq.audio_message, r.ready.as_ref().map(|c| &c.key),
        r.contexts.each_ref().map(|c| c.as_ref().map(|c| c.identity)),
        r.paused.context.as_ref().map(|c| (c.identity,c.retired.load(Ordering::Acquire),c.latest_job.load(Ordering::Acquire))),
        r.next_job, r.general.owners(),r.general.has_pending(),r.lane_epoch);
    if let Some(service) = &r.service {
        let q = service.shared.queue.lock().unwrap();
        eprintln!("compiler queue: active={:?}; pending={:?}; result={:?}; leased={:?}",
            q.active,q.pending.as_ref().map(|j| &j.key),q.result.as_ref().map(|r| &r.job.key),q.leased);
    }
}
fn no_start(trace: &output::Trace) {
    let sessions = trace.sessions.lock().unwrap();
    assert_eq!(sessions.len(), 1);
    let stats = sessions[0].lock().unwrap();
    assert_eq!(stats.starts, 0);
    assert_eq!(stats.submitted, 0);
}
fn close_startup(owner: &mut Owner) {
    owner.close_output();
    wait(|| {
        owner.poll_retirement();
        owner.retiring.is_none()
    });
    assert!(
        owner
            .eq_runtime
            .compiler
            .contexts
            .iter()
            .all(Option::is_none)
    );
    assert!(
        owner
            .eq_runtime
            .compiler
            .render_records
            .iter()
            .all(Option::is_none)
    );
    assert!(owner.eq_runtime.compiler.lane.is_none());
    assert_eq!(owner.eq_runtime.compiler.general.owners(), 0);
    assert!(!owner.eq_runtime.compiler.general.has_pending());
}

#[test]
fn live_preflight_actual_startup_output_failure_and_stale_generation_keep_exact_status() {
    let sandbox = Sandbox::new("eq-deferred-start-output-failure");
    let mut owner = owner(&sandbox, document());
    let app = app(&owner);
    let source = imported(&owner, &sandbox, 1, 8192);
    let id = owner.view.eq.saved.active_profile_id;
    owner.eq_runtime.compiler.next_live_decision = Some(SavedLiveDecision::Deferred(
        c::LiveDeferralReason::Unqualified,
    ));
    let token = saved(&mut owner, &app, preamp(id, -10.0));
    owner.playback = Some(
        DevicePlayback::with_output_factory(
            owner.audio_engine.handle(),
            EndpointPolicy::Default,
            Box::new(|_, _| {
                Err(crate::playback::session::Fault::Transport(
                    crate::playback::typed_transport::Error::WriteFailed,
                ))
            }),
        )
        .unwrap(),
    );
    owner
        .playback
        .as_ref()
        .unwrap()
        .enable_eq_lifecycle()
        .unwrap();
    let setup = owner
        .eq_explicit_startup_setup_with(Some(QualifiedStartupAdmission(())))
        .unwrap();
    setup
        .as_ref()
        .unwrap()
        .capture(owner.playback.as_ref().unwrap())
        .unwrap();
    let generation = play(&mut owner, &source, 8192);
    owner.eq_startup_admitted(setup, generation);
    let mut failed = None;
    wait(|| {
        let snapshot = owner.refresh_playback_snapshot().unwrap();
        if snapshot.failure.is_some() {
            failed = Some(snapshot);
            true
        } else {
            false
        }
    });
    assert!(matches!(
        owner.view.eq.deferred.unwrap().start,
        c::DeferredStartState::StartupFailed {
            reason: c::DspReason::OutputRetired,
            ..
        }
    ));
    let failed = failed.unwrap();
    assert!(
        owner.eq_runtime.compiler.startup_attempt.is_some(),
        "failed generation remains bound while native receipts can still be pending"
    );
    assert_eq!(failed.generation, generation);
    assert_eq!(failed.submitted_content_frames, 0);
    assert!(owner.view.eq.applied.is_none());
    let newer = owner
        .eq_explicit_startup_setup_with(Some(QualifiedStartupAdmission(())))
        .unwrap();
    owner.eq_startup_admitted(newer, generation.checked_add(1).unwrap());
    let pending = owner.view.eq.deferred;
    owner.eq_observe_startup(&failed);
    owner.eq_refuse_initial_dsp(
        NonZeroU64::new(generation).unwrap(),
        c::DspReason::NumericalFault,
    );
    assert_eq!(
        owner.view.eq.deferred, pending,
        "old output failure/refusal cannot fail a newer attempt"
    );
    app.try_take_eq_result(token).unwrap().unwrap();
    close_startup(&mut owner);
}

#[test]
fn initial_coordinator_saved_supersession_then_resume_use_actual_startup_barrier() {
    let sandbox = Sandbox::new("eq-initial-coordinator-resume");
    let mut owner = owner(&sandbox, document());
    let app = app(&owner);
    let source = imported(&owner, &sandbox, 1, 8192);
    let trace = Arc::new(output::Trace::default());
    trace.buffer_frames.store(512, Ordering::Release);
    trace.hold.store(true, Ordering::Release);
    let release = output::Release(trace.clone());
    owner.playback = Some(player(&owner, &trace));
    owner.view.gain = 0.25;
    let publication = hold_publication(&mut owner);
    let setup = capture_startup(&mut owner);
    let first_epoch = play(&mut owner, &source, 8192);
    owner.eq_startup_admitted(Some(setup), first_epoch);
    wait(|| {
        tick(&mut owner);
        prepared_key(&owner).is_some()
    });
    let obsolete = prepared_key(&owner).unwrap().clone();
    no_start(&trace);
    assert_ne!(
        publication.seen.load(Ordering::Acquire) & crate::application::startup_probe::PUBLICATION_HELD,
        0,
        "the actual general candidate reached the publication hold"
    );
    // Real durable save replaces the already prepared initial revision before
    // native service. Ready ACK and desired metadata never release the barrier.
    let profile = owner.view.eq.saved.active_profile_id;
    let token = saved(
        &mut owner,
        &app,
        c::ProfileAction::SetPreamp {
            profile,
            branch: c::PreampBranch::WithoutGain,
            value: c::PreampDb::new(-6.0).unwrap(),
        },
    );
    wait(|| {
        tick(&mut owner);
        prepared_key(&owner).is_some_and(|key| key.token == token)
    });
    let latest = prepared_key(&owner).unwrap().clone();
    assert!(latest.dsp_revision > obsolete.dsp_revision);
    assert_eq!(latest.document_revision, owner.view.eq.saved.revision);
    no_start(&trace);
    publication.hold_publication.store(false, Ordering::Release);
    wait(|| {
        owner.eq_publish_available(Some(QualifiedLiveAdmission(())));
        tick(&mut owner);
        owner
            .view
            .eq
            .applied
            .as_ref()
            .is_some_and(|a| a.key == latest)
    });
    assert_eq!(latest.identity.output_epoch, first_epoch);
    assert!(
        owner
            .view
            .eq
            .gains
            .applied()
            .unwrap()
            .matches_applied(owner.view.eq.applied.as_ref().unwrap())
    );
    assert_eq!(
        owner
            .view
            .eq
            .gains
            .applied()
            .unwrap()
            .facts()
            .selection()
            .requested_db,
        -6.0
    );
    assert_eq!(owner.pause_outcome(), TransportOutcome::Accepted);
    drop(release);
    wait(|| {
        tick(&mut owner);
        owner.output_control_settled()
    });
    let consumed = owner
        .playback
        .as_ref()
        .unwrap()
        .snapshot()
        .played_position_frames;
    assert!(consumed > 0 && consumed < 8192);
    let retained = owner.view.eq.gains.applied().unwrap().clone();
    // This control inspects preparation of the retained paused tuple. Ordinary
    // Save instead retains PendingUntilResume, covered by deferral controls.
    owner.eq_runtime.compiler.next_live_decision = Some(SavedLiveDecision::PreparationOnly);
    let paused_edit = saved(
        &mut owner,
        &app,
        c::ProfileAction::SetPreamp {
            profile,
            branch: c::PreampBranch::WithoutGain,
            value: c::PreampDb::new(-9.0).unwrap(),
        },
    );
    let mut report = Instant::now();
    wait(|| {
        service(&mut owner);
        if report.elapsed() > Duration::from_secs(2) { diagnostic(&owner); report=Instant::now(); }
        prepared_key(&owner).is_some_and(|key| key.token == paused_edit)
    });
    assert!(Arc::ptr_eq(
        owner.view.eq.gains.applied().unwrap(),
        &retained
    ));
    assert!(owner.eq_runtime.compiler.lane.is_none());
    trace.hold.store(false, Ordering::Release);
    publication.hold_publication.store(true, Ordering::Release);
    let setup = capture_startup(&mut owner);
    let second_epoch = owner.playback.as_mut().unwrap().resume().unwrap();
    owner.eq_startup_admitted(Some(setup), second_epoch);
    assert_ne!(second_epoch, first_epoch);
    wait(|| {
        tick(&mut owner);
        prepared_key(&owner).is_some_and(|key| key.identity.output_epoch == second_epoch)
    });
    {
        let sessions = trace.sessions.lock().unwrap();
        assert_eq!(sessions.len(), 2);
        let stats = sessions[1].lock().unwrap();
        assert_eq!((stats.starts, stats.submitted), (0, 0));
    }
    assert!(Arc::ptr_eq(
        owner.view.eq.gains.applied().unwrap(),
        &retained
    ));
    let resume_key = prepared_key(&owner).unwrap().clone();
    publication.hold_publication.store(false, Ordering::Release);
    wait(|| {
        owner.eq_publish_available(Some(QualifiedLiveAdmission(())));
        tick(&mut owner);
        owner
            .view
            .eq
            .applied
            .as_ref()
            .is_some_and(|a| a.key == resume_key)
    });
    assert_eq!(resume_key.document_revision, owner.view.eq.saved.revision);
    assert!(resume_key.dsp_revision > latest.dsp_revision);
    assert_eq!(
        owner
            .view
            .eq
            .gains
            .applied()
            .unwrap()
            .facts()
            .selection()
            .requested_db,
        -9.0
    );
    close_startup(&mut owner);
}

#[test]
fn initial_coordinator_actual_setup_admission_failure_refuses_and_joins_without_frames() {
    let sandbox = Sandbox::new("eq-initial-setup-admission-refusal");
    let mut owner = owner(&sandbox, document());
    let source = imported(&owner, &sandbox, 1, 4093);
    let trace = Arc::new(output::Trace::default());
    trace.buffer_frames.store(512, Ordering::Release);
    owner.playback = Some(player(&owner, &trace));
    capture_startup(&mut owner);
    play(&mut owner, &source, 4093);
    // Actual context admission failure, after control capture and before Ready.
    owner.eq_runtime.compiler.closed = true;
    wait(|| {
        owner.refresh_playback_snapshot();
        owner
            .playback
            .as_ref()
            .unwrap()
            .snapshot()
            .failure
            .is_some()
            && owner.playback.as_ref().unwrap().workers_finished()
    });
    no_start(&trace);
    assert!(owner.view.eq.applied.is_none());
    assert!(
        owner
            .view
            .eq
            .audio_message
            .contains("context admission refused")
    );
    close_startup(&mut owner);
    assert!(trace.sessions.lock().unwrap()[0].lock().unwrap().closed);
}

#[test]
fn initial_coordinator_explicit_refusal_and_cancel_never_start_flat_audio() {
    let sandbox = Sandbox::new("eq-initial-coordinator-refusal");
    let mut owner = owner(&sandbox, document());
    let source = imported(&owner, &sandbox, 1, 4093);
    let trace = Arc::new(output::Trace::default());
    trace.buffer_frames.store(512, Ordering::Release);
    owner.playback = Some(player(&owner, &trace));
    let _publication = hold_publication(&mut owner);
    let setup = capture_startup(&mut owner);
    let epoch = play(&mut owner, &source, 4093);
    owner.eq_startup_admitted(Some(setup), epoch);
    wait(|| {
        tick(&mut owner);
        prepared_key(&owner).is_some()
    });
    no_start(&trace);
    // Exercise actual Busy: desired metadata already occupies the one-item
    // lane if not yet consumed. Exact refusal survives until the next tick.
    let epoch = owner.eq_runtime.compiler.lane_epoch.unwrap();
    owner.eq_refuse_initial_dsp(epoch, c::DspReason::UnsafeCombination);
    wait(|| {
        owner.eq_compiler_tick();
        let snapshot = owner.refresh_playback_snapshot().unwrap();
        snapshot.failure.is_some() && owner.playback.as_ref().unwrap().workers_finished()
    });
    no_start(&trace);
    assert!(owner.view.eq.applied.is_none());
    assert!(owner.view.eq.gains.applied().is_none());
    close_startup(&mut owner);

    // A new actual setup is cancelled while its barrier waits for Prepared.
    owner.playback = Some(player(&owner, &trace));
    let setup = capture_startup(&mut owner);
    let epoch = play(&mut owner, &source, 4093);
    owner.eq_startup_admitted(Some(setup), epoch);
    wait(|| {
        tick(&mut owner);
        prepared_key(&owner).is_some()
    });
    close_startup(&mut owner);
    for session in trace.sessions.lock().unwrap().iter() {
        let stats = session.lock().unwrap();
        assert_eq!((stats.starts, stats.submitted), (0, 0));
        assert!(stats.closed);
    }
}

#[test]
fn final_output_retirement_before_queued_b_promotion_prepares_paused_b_from_real_events() {
    fn wait_stage(trace: &output::Trace, stage: &str, mut action: impl FnMut() -> bool) {
        let started = Instant::now();
        while !action() {
            if started.elapsed() > Duration::from_secs(15) {
                // A failed assertion must release the fixture's halted owner
                // before unwinding; this does not satisfy the tested predicate.
                trace.release.store(true, Ordering::Release);
                panic!("actual final-halt stage did not complete: {stage}");
            }
            thread::yield_now();
        }
    }
    let sandbox = Sandbox::new("eq-final-halt-b-paused");
    let mut owner = owner(&sandbox, document());
    let _publication = hold_publication(&mut owner);
    let app = app(&owner);
    let a = imported(&owner, &sandbox, 1, 8192);
    let b = imported(&owner, &sandbox, 2, 8192);
    let trace = Arc::new(output::Trace::default());
    trace.buffer_frames.store(512, Ordering::Release);
    trace.hold.store(true, Ordering::Release);
    let release = output::Release(trace.clone());
    let playback = player(&owner, &trace);
    playback.enable_continuous();
    // Fake endpoint only: the known nonzero prefix locates physical preroll.
    // DevicePlayback otherwise starts at mute, which defeats that fixture oracle.
    playback.set_gain(1.0).unwrap();
    owner.playback = Some(playback);
    let epoch = play(&mut owner, &a, 8192);
    wait_stage(
        &trace,
        "actual A context and coefficient owner before B admission",
        || {
            tick(&mut owner);
            owner.eq_runtime.compiler.contexts[0].is_some()
                && prepared_key(&owner).is_some()
        },
    );
    let a_identity = owner.eq_runtime.compiler.contexts[0]
        .as_ref()
        .unwrap()
        .identity;
    let b_session = owner
        .playback
        .as_ref()
        .unwrap()
        .queue_successor(Some(&b), owner.library.database_generation(), 1)
        .unwrap()
        .unwrap();
    let mut diagnostic = Instant::now();
    wait_stage(&trace, "A held at8188 and real B content queued", || {
        // Renderer may submit an initial starvation preroll before generated
        // content arrives. Locate this fixture's known nonzero first frame;
        // hold/halt clocks are relative to content, not physical array index0.
        if let Some(stats) = trace.sessions.lock().unwrap().first() {
            let stats = stats.lock().unwrap();
            if let Some(origin) = stats
                .samples
                .chunks_exact(2)
                .position(|frame| frame.iter().any(|sample| *sample != 0.0))
            {
                trace.hold_origin.store(origin + 8172, Ordering::Release);
            }
        }
        let snapshot = owner.playback.as_ref().unwrap().snapshot();
        if diagnostic.elapsed() > Duration::from_secs(2) {
            eprintln!(
                "pre-halt source={} frame={} origin={} state={:?}; contexts={:?}",
                snapshot.source_session,
                snapshot.played_position_frames,
                trace.hold_origin.load(Ordering::Acquire),
                snapshot.state,
                owner
                    .eq_runtime
                    .compiler
                    .contexts
                    .each_ref()
                    .map(|c| c.as_ref().map(|c| c.identity))
            );
            diagnostic = Instant::now();
        }
        snapshot.played_position_frames == 8188 && snapshot.submitted_content_frames > 8196
    });
    assert_eq!(owner.pause_outcome(), TransportOutcome::Accepted);
    let expected = owner.eq_runtime.compiler.contexts[1]
        .as_ref()
        .unwrap()
        .clone();
    assert_eq!(expected.identity.source_generation, b_session);
    assert_eq!(
        owner
            .eq_runtime
            .compiler
            .paused
            .context
            .as_ref()
            .unwrap()
            .identity,
        a_identity
    );
    wait_stage(&trace, "original halt entered", || {
        trace.entered.load(Ordering::Acquire)
    });
    let profile = owner.view.eq.saved.active_profile_id;
    // Exercise paused preparation after final-consumption rebinding. This is
    // the explicit preparation-only fixture, not ordinary paused Save admission.
    owner.eq_runtime.compiler.next_live_decision = Some(SavedLiveDecision::PreparationOnly);
    let token = saved(
        &mut owner,
        &app,
        c::ProfileAction::SetPreamp {
            profile,
            branch: c::PreampBranch::WithoutGain,
            value: c::PreampDb::new(-1.0).unwrap(),
        },
    );
    app.try_take_eq_result(token).unwrap().unwrap();
    trace.release.store(true, Ordering::Release);
    let mut final_snapshot = None;
    wait_stage(&trace, "R final joined snapshot before I dispatch", || {
        // Poll only R. Both final Promoted(B) and OutputRetired are queued
        // before I dispatches either, preserving the production priority race.
        let snapshot = owner.playback.as_ref().unwrap().snapshot();
        let done = snapshot.state == DeviceState::Paused
            && snapshot.worker_completed
            && snapshot.output_stop_acknowledged;
        if done {
            final_snapshot = Some(snapshot);
        }
        done
    });
    let final_snapshot = final_snapshot.unwrap();
    assert_eq!(final_snapshot.source_session, b_session);
    assert_eq!(
        final_snapshot.played_position_frames, 4,
        "halt8196 crosses A8192 into B4, excluding physical preroll"
    );
    let first = owner.playback.as_ref().unwrap().take_eq_event().unwrap();
    assert!(
        matches!(first.kind(),EqPlaybackEventKind::OutputRetired {proof}
        if proof.output_epoch().get() == epoch && proof.owner_joined() && proof.cleanup_safe())
    );
    wait_stage(&trace, "I paused Ready matches final B", || {
        owner.eq_dispatch_lifecycle(false);
        service(&mut owner);
        if diagnostic.elapsed() > Duration::from_secs(2) { self::diagnostic(&owner); diagnostic=Instant::now(); }
        owner
            .view
            .eq
            .dsp
            .as_ref()
            .is_some_and(|d| d.key.token == token && d.state == c::DspState::Ready)
    });
    let key = &owner.view.eq.dsp.as_ref().unwrap().key;
    assert_eq!(key.identity, expected.identity);
    assert_eq!(key.source, expected.captured().source);
    assert_ne!(key.identity, a_identity);
    assert!(owner.view.eq.applied.is_none());
    assert!(owner.view.eq.dsp.as_ref().unwrap().accepted_span.is_none());
    assert!(
        owner
            .eq_runtime
            .compiler
            .contexts
            .iter()
            .all(Option::is_none)
    );
    assert!(owner.eq_runtime.compiler.lane.is_none());
    assert!(!owner.playback.as_ref().unwrap().eq_lifecycle_pending());
    assert_eq!(trace.active.load(Ordering::Acquire), 0);
    owner.eq_discard_paused();
    wait(|| {
        service(&mut owner);
        state(&owner, token).is_none()
    });
    drop(release);
    owner.close_output();
    wait(|| {
        owner.poll_retirement();
        owner.retiring.is_none()
    });
}

#[test]
fn actual_pre_start_output_capture_installs_before_ready_and_native_ack_is_separate() {
    let sandbox = Sandbox::new("eq-output-pre-start-consumer");
    let mut owner = owner(&sandbox, document());
    let _publication = hold_publication(&mut owner);
    let source = imported(&owner, &sandbox, 1, 4093);
    let trace = Arc::new(output::Trace::default());
    trace.buffer_frames.store(512, Ordering::Release);
    trace.hold.store(true, Ordering::Release);
    let release = output::Release(trace.clone());
    owner.playback = Some(player(&owner, &trace));
    owner.playback.as_ref().unwrap().set_gain(0.125).unwrap();
    owner.view.gain = 0.25;
    owner.view.gain_processed = 0; // restored setting is a valid initial intent
    let setup = owner
        .eq_capture_output_setup(QualifiedLiveAdmission(()))
        .unwrap();
    assert!(owner.view.eq.output.accepted.is_none());
    assert!(!owner.eq_runtime.compiler.output.has_submission());
    let epoch = play(&mut owner, &source, 4093);
    wait(|| {
        tick(&mut owner);
        owner.view.eq.output.submitted_revision == Some(setup.revision)
    });
    let installed = owner
        .eq_runtime
        .compiler
        .lane
        .as_ref()
        .unwrap()
        .installed_output_setup()
        .unwrap();
    assert_eq!(installed.intent, setup);
    assert_eq!(installed.output_epoch.get(), epoch);
    assert_eq!(installed.rate, 48000);
    assert_eq!(installed.native_target, 0.25);
    assert!(
        owner.eq_runtime.compiler.output.pending_command().is_none(),
        "actual Ready does not restart the installed ramp"
    );
    assert!(
        owner.view.eq.output.accepted.is_none(),
        "installation/Ready is not actual new-only ramp acceptance"
    );
    trace.hold.store(false, Ordering::Release);
    wait(|| {
        let snapshot = tick(&mut owner);
        snapshot.state == DeviceState::Ended
            && !owner.playback.as_ref().unwrap().eq_lifecycle_pending()
    });
    let accepted = owner.view.eq.output.accepted.unwrap();
    assert_eq!(accepted.revision, setup.revision);
    assert_eq!(accepted.span.output_epoch.get(), epoch);
    let sessions = trace.sessions.lock().unwrap();
    let stats = sessions[0].lock().unwrap();
    // Physical setup includes its actual preroll; source and native array
    // indices are not interchangeable. The generated ramp's consecutive sample
    // slope after the output ramp is an independent exact source/gain oracle.
    let slope = 0.1_f64 / 1024.0 * 0.25;
    for pair in stats.samples[2400..2490].windows(2) {
        assert!(
            ((pair[1] - pair[0]) - slope).abs() < 1e-17,
            "final output applies once despite legacy service gain0.125"
        );
    }
    assert!(
        stats.samples[0].abs() < (0.025_f64 * 0.25),
        "first real frames pass through the pre-Start zero-to-target ramp"
    );
    assert!(stats.closed);
    drop(stats);
    drop(sessions);
    drop(release);
    owner.close_output();
    wait(|| {
        owner.poll_retirement();
        owner.retiring.is_none()
    });
    assert_eq!(owner.view.eq.output.accepted, Some(accepted));
}

#[test]
fn actual_three_track_dispatch_waits_for_compiler_completion_then_admits_c_once() {
    let sandbox = Sandbox::new("eq-dispatch-three-track");
    let mut owner = owner(&sandbox, document());
    let _publication = hold_publication(&mut owner);
    let a = imported(&owner, &sandbox, 1, 4093);
    let b = imported(&owner, &sandbox, 2, 3071);
    let c = imported(&owner, &sandbox, 3, 2053);
    let trace = Arc::new(output::Trace::default());
    trace.buffer_frames.store(512, Ordering::Release);
    trace.hold.store(true, Ordering::Release);
    let release = output::Release(trace.clone());
    owner.eq_runtime.compiler.service =
        Some(Service::new(EQ_COMPILER_WORK_BYTES, Arc::downgrade(&owner.shared)).unwrap());
    let gate = owner
        .eq_runtime
        .compiler
        .service
        .as_ref()
        .unwrap()
        .shared
        .gate
        .clone();
    let hold = gate.arm();
    let playback = player(&owner, &trace);
    playback.enable_continuous();
    owner.playback = Some(playback);
    let epoch = play(&mut owner, &a, 4093);
    let b_session = owner
        .playback
        .as_ref()
        .unwrap()
        .queue_successor(Some(&b), owner.library.database_generation(), 1)
        .unwrap()
        .unwrap();
    wait(|| {
        tick(&mut owner);
        gate.reached.load(Ordering::Acquire)
    });
    let a_id = owner.eq_runtime.compiler.contexts[0]
        .as_ref()
        .unwrap()
        .identity;
    assert_eq!(owner.eq_runtime.compiler.lane_epoch.unwrap().get(), epoch);
    assert!(owner.eq_runtime.compiler.next_job >= 1);
    trace.hold.store(false, Ordering::Release);
    let mut retained = None;
    wait(|| {
        tick(&mut owner);
        let event = owner.playback.as_ref().unwrap().take_eq_event();
        if event.as_ref().is_some_and(|event|matches!(event.kind(),EqPlaybackEventKind::SourceRetired {identity} if *identity==a_id)){retained=event;true}else{false}
    });
    let retained = retained.unwrap();
    for _ in 0..5 {
        tick(&mut owner);
        assert!(Arc::ptr_eq(
            &retained,
            &owner.playback.as_ref().unwrap().take_eq_event().unwrap()
        ));
        assert!(!owner.playback.as_ref().unwrap().needs_successor());
        assert_eq!(
            owner.eq_runtime.compiler.contexts[0]
                .as_ref()
                .unwrap()
                .identity,
            a_id
        );
    }
    drop(hold);
    wait(|| {
        tick(&mut owner);
        owner.playback.as_ref().unwrap().needs_successor()
            && owner.eq_runtime.compiler.contexts[0]
                .as_ref()
                .is_some_and(|ctx| ctx.identity.source_generation == b_session)
    });
    let c_session = owner
        .playback
        .as_ref()
        .unwrap()
        .queue_successor(Some(&c), owner.library.database_generation(), 1)
        .unwrap()
        .unwrap();
    let mut finished = false;
    let mut end = None;
    wait(|| {
        let snapshot = tick(&mut owner);
        let playback = owner.playback.as_ref().unwrap();
        if snapshot.source_session == c_session && playback.needs_successor() && !finished {
            playback.queue_successor(None, 0, 0).unwrap();
            finished = true;
        }
        if snapshot.state == DeviceState::Ended && !playback.eq_lifecycle_pending() {
            end = Some(snapshot);
            true
        } else {
            false
        }
    });
    let end = end.unwrap();
    assert!(finished);
    assert_eq!(end.played_position_frames, 2053);
    assert_eq!(end.submitted_content_frames, 9217);
    assert!(
        owner
            .eq_runtime
            .compiler
            .contexts
            .iter()
            .all(Option::is_none)
    );
    assert!(owner.eq_runtime.compiler.lane.is_none());
    wait(|| {
        owner.eq_compiler_tick();
        owner
            .shared
            .eq
            .lock()
            .unwrap()
            .slots
            .iter()
            .all(Option::is_none)
    });
    assert!(
        owner.view.eq.applied.is_none(),
        "Processing publication remains held throughout actual playback"
    );
    let sessions = trace.sessions.lock().unwrap();
    assert_eq!(sessions.len(), 1);
    let stats = sessions[0].lock().unwrap();
    assert_eq!((stats.starts, stats.halts), (1, 1));
    assert!(stats.closed);
    eprintln!(
        "Actual R->I A/B/C: accepted={} final_cursor={} original_epoch={} compile_jobs={}",
        end.submitted_content_frames,
        end.played_position_frames,
        epoch,
        owner.eq_runtime.compiler.next_job
    );
    drop(stats);
    drop(sessions);
    drop(release);
    owner.close_output();
    wait(|| {
        owner.poll_retirement();
        owner.retiring.is_none()
    });
    assert!(!owner.eq_lifecycle_failed());
}

#[test]
fn actual_retiring_player_keeps_proof_until_cancel_completion_and_allows_new_explicit_session() {
    let sandbox = Sandbox::new("eq-dispatch-retiring");
    let mut owner = owner(&sandbox, document());
    let source = imported(&owner, &sandbox, 1, 8192);
    let trace = Arc::new(output::Trace::default());
    trace.buffer_frames.store(512, Ordering::Release);
    trace.hold.store(true, Ordering::Release);
    let release = output::Release(trace.clone());
    owner.eq_runtime.compiler.service =
        Some(Service::new(EQ_COMPILER_WORK_BYTES, Arc::downgrade(&owner.shared)).unwrap());
    let gate = owner
        .eq_runtime
        .compiler
        .service
        .as_ref()
        .unwrap()
        .shared
        .gate
        .clone();
    let hold = gate.arm();
    owner.playback = Some(player(&owner, &trace));
    let epoch = play(&mut owner, &source, 8192);
    wait(|| {
        tick(&mut owner);
        gate.reached.load(Ordering::Acquire)
    });
    owner.close_output();
    assert!(owner.retiring.is_some());
    trace.hold.store(false, Ordering::Release);
    drop(release);
    let mut proof = None;
    wait(|| {
        owner.poll_retirement();
        if let Some(retiring) = &owner.retiring {
            if let Some(event) = retiring.playback.take_eq_event() {
                if matches!(event.kind(), EqPlaybackEventKind::OutputRetired { .. }) {
                    proof = Some(event);
                    return true;
                }
            }
        }
        false
    });
    assert!(
        owner.retiring.is_some(),
        "Actual joined proof must wait for compiler ACK before player consumption"
    );
    assert!(
        owner.eq_runtime.compiler.lane.is_none(),
        "Output lane is detached independently of compiler completion"
    );
    assert!(
        owner
            .shared
            .eq
            .lock()
            .unwrap()
            .slots
            .iter()
            .flatten()
            .any(|s| s.status.owners_pending)
    );
    let proof = proof.unwrap();
    assert_eq!(proof.key().output_epoch().get(), epoch);
    drop(hold);
    wait(|| {
        owner.poll_retirement();
        owner.retiring.is_none()
    });
    assert!(
        owner
            .eq_runtime
            .compiler
            .contexts
            .iter()
            .all(Option::is_none)
    );
    assert!(owner.playback_join_failures.first.is_none());
    assert!(!owner.eq_lifecycle_failed());
    assert!(!owner.eq_runtime.compiler.closed);
    // The normal owner tick retries reclamation if the compiler queue was busy
    // while processing the joined output's final acknowledgment.
    wait(|| {
        owner.eq_compiler_tick();
        owner
            .shared
            .eq
            .lock()
            .unwrap()
            .slots
            .iter()
            .all(Option::is_none)
    });
    owner.playback = Some(player(&owner, &trace));
    let next = play(&mut owner, &source, 8192);
    assert!(next > epoch);
    let mut ended = None;
    wait(|| {
        let snapshot = tick(&mut owner);
        if snapshot.state == DeviceState::Ended
            && !owner.playback.as_ref().unwrap().eq_lifecycle_pending()
        {
            ended = Some(snapshot);
            true
        } else {
            false
        }
    });
    assert_eq!(ended.unwrap().played_position_frames, 8192);
    assert!(owner.eq_runtime.compiler.lane.is_none());
    let sessions = trace.sessions.lock().unwrap();
    assert_eq!(sessions.len(), 2);
    assert!(sessions.iter().all(|stats| stats.lock().unwrap().closed));
    drop(sessions);
    owner.close_output();
    wait(|| {
        owner.poll_retirement();
        owner.retiring.is_none()
    });
}

#[test]
fn actual_ready_full_admission_retries_same_installed_context_without_duplicate_job() {
    let sandbox = Sandbox::new("eq-dispatch-four-busy");
    let mut owner = owner(&sandbox, document());
    let source = imported(&owner, &sandbox, 1, 4093);
    let app = app(&owner);
    let id = owner.view.eq.saved.active_profile_id;
    let tokens: Vec<_> = (0..4)
        .map(|_| {
            app.try_eq_action(
                c::ProfileAction::SetEqEnabled {
                    profile: id,
                    enabled: true,
                },
                owner.view.eq.saved.revision,
            )
            .unwrap()
        })
        .collect();
    owner.eq_tick();
    let trace = Arc::new(output::Trace::default());
    trace.buffer_frames.store(512, Ordering::Release);
    trace.hold.store(true, Ordering::Release);
    let release = output::Release(trace.clone());
    owner.playback = Some(player(&owner, &trace));
    play(&mut owner, &source, 4093);
    wait(|| {
        tick(&mut owner);
        owner.eq_runtime.compiler.contexts[0].is_some()
    });
    let context = owner.eq_runtime.compiler.contexts[0]
        .as_ref()
        .unwrap()
        .clone();
    let ready = owner.playback.as_ref().unwrap().take_eq_event().unwrap();
    assert!(matches!(ready.kind(), EqPlaybackEventKind::Ready { .. }));
    // The full mailbox defers the initial plan past the first accepted write.
    // Its late refusal must leave the already started output running.
    wait(|| tick(&mut owner).submitted_content_frames > 0);
    for _ in 0..5 {
        tick(&mut owner);
        assert!(Arc::ptr_eq(
            &context,
            owner.eq_runtime.compiler.contexts[0].as_ref().unwrap()
        ));
        assert!(Arc::ptr_eq(
            &ready,
            &owner.playback.as_ref().unwrap().take_eq_event().unwrap()
        ));
        assert_eq!(owner.eq_runtime.compiler.next_job, 0);
    }
    assert_eq!(
        app.try_take_eq_result(tokens[0]).unwrap().unwrap().phase,
        EqOperationPhase::NoChange
    );
    wait(|| {
        tick(&mut owner);
        owner.playback.as_ref().unwrap().take_eq_event().is_none()
    });
    assert_eq!(owner.eq_runtime.compiler.next_job, 1);
    for _ in 0..5 {
        tick(&mut owner);
        assert_eq!(owner.eq_runtime.compiler.next_job, 1);
    }
    for token in &tokens[1..] {
        app.try_take_eq_result(*token).unwrap().unwrap();
    }
    drop(context);
    drop(ready);
    trace.hold.store(false, Ordering::Release);
    drop(release);
    wait(|| {
        let snapshot = tick(&mut owner);
        snapshot.state == DeviceState::Ended
            && !owner.playback.as_ref().unwrap().eq_lifecycle_pending()
    });
    assert!(
        owner
            .shared
            .eq
            .lock()
            .unwrap()
            .slots
            .iter()
            .all(Option::is_none)
    );
    owner.close_output();
    wait(|| {
        owner.poll_retirement();
        owner.retiring.is_none()
    });
}
