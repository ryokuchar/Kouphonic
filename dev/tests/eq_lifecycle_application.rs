// GPL-3.0-only. Actual SQL/provider/serial/output-owner events with generated PCM.
use super::*;
use crate::{
    application::{EqCompileContext, EqOutputRetirementProof},
    pcm, playback,
    query::TrackId,
    settings,
    test_support::Sandbox,
    worker::{LibraryResult, LibrarySource, LibraryWorker},
};
use std::time::{Duration, Instant};
#[path = "support/application_live_output.rs"]
mod output;
fn until<T>(mut action: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(v) = action() {
            return v;
        }
        assert!(Instant::now() < end, "Owner event did not complete");
        std::thread::sleep(Duration::from_millis(1));
    }
}
fn wave(path: &std::path::Path, frames: u32) {
    let mut bytes = Vec::new();
    bytes.extend(b"RIFF");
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
    for i in 0..frames * 2 {
        bytes.extend(((f64::from(i % 997) / 1024.0 - 0.25) * 0.1).to_le_bytes());
    }
    std::fs::write(path, bytes).unwrap();
}
fn import(library: &LibraryWorker, path: &std::path::Path, track: i64) -> LibrarySource {
    let request = library.try_import(path).unwrap();
    until(|| {
        let p = library.import_progress();
        (p.request_id == request && p.finished() && p.completion_fence).then_some(())
    });
    library
        .try_source(TrackId::new(track).unwrap(), 31)
        .unwrap();
    until(|| match library.try_result() {
        Some(LibraryResult::Source {
            request_id: 31,
            source,
            ..
        }) => source,
        _ => None,
    })
}
#[test]
fn actual_ready_retirement_ack_and_three_track_promotion_keep_two_raw_captures() {
    let fixture = Sandbox::new("eq-lifecycle");
    let library = LibraryWorker::start(fixture.paths.clone()).unwrap();
    let mut engine = app_engine::start_with_output::<output::Factory>(
        library.playback_authority(),
        crate::decoder_provider::OptionalRuntime::unavailable("Generated lifecycle fixture"),
    )
    .unwrap();
    library
        .install_technical_probe(engine.handle().probe())
        .unwrap();
    let mut sources = Vec::new();
    for (index, frames) in [4093, 3071, 2053].into_iter().enumerate() {
        let path = fixture.paths.root().join(format!("generated-{index}.wav"));
        wave(&path, frames);
        sources.push(import(&library, &path, index as i64 + 1));
    }
    let trace = Arc::new(output::Trace::default());
    trace.buffer_frames.store(512, Ordering::Release);
    let sink = trace.clone();
    let mut player = DevicePlayback::with_output_factory(
        engine.handle(),
        EndpointPolicy::Default,
        Box::new(move |_, generation| {
            Ok((
                output::Factory {
                    trace: sink.clone(),
                    generation,
                },
                output::signals(),
            ))
        }),
    )
    .unwrap();
    player.enable_eq_lifecycle().unwrap();
    player.enable_continuous();
    player.set_gain(0.01).unwrap();
    let format = DecoderFormat {
        sample_rate: 48000,
        channels: 2,
        bits_per_sample: 64,
        total_frames: 4093,
    };
    let epoch = player
        .play_source(&sources[0], format, library.database_generation(), 1)
        .unwrap();
    let b = player
        .queue_successor(Some(&sources[1]), library.database_generation(), 1)
        .unwrap()
        .unwrap();
    let mut contexts: [Option<(pcm::Identity, Arc<EqCompileContext>)>; 2] = Default::default();
    let mut ready_count = 0;
    let mut retired = Vec::new();
    let mut promoted = Vec::new();
    let mut pending_source = None;
    let mut held_ticks = 0;
    let mut c = None;
    let mut finished = false;
    let mut got_output = false;
    let end = until(|| {
        let snapshot = player.snapshot();
        assert!(snapshot.failure.is_none(), "{snapshot:?}");
        assert!(player.eq_lifecycle_error().is_none());
        if let Some(event) = player.take_eq_event() {
            match event.kind() {
                EqPlaybackEventKind::Ready { role, ready } => {
                    assert!(ready.dsp_facts.as_ref().unwrap().loudness.is_some());
                    let context = Arc::new(
                        EqCompileContext::from_ready(ready, event.key().basis_revision()).unwrap(),
                    );
                    let slot = if *role == EqReadyRole::Current { 0 } else { 1 };
                    assert!(contexts[slot].is_none());
                    contexts[slot] = Some((ready.identity, context));
                    ready_count += 1;
                    player.ack_eq_event(event.key()).unwrap();
                }
                EqPlaybackEventKind::SourceRetired { identity } => {
                    if retired.is_empty() && held_ticks < 5 {
                        if let Some(previous) = &pending_source {
                            assert!(Arc::ptr_eq(previous, &event));
                        }
                        pending_source = Some(event.clone());
                        held_ticks += 1;
                        assert!(
                            !player.needs_successor(),
                            "No C capture before A's actual compiler ACK"
                        );
                    } else {
                        for slot in &mut contexts {
                            if slot.as_ref().is_some_and(|(id, _)| id == identity) {
                                *slot = None;
                            }
                        }
                        retired.push(*identity);
                        player.ack_eq_event(event.key()).unwrap();
                        pending_source = None;
                    }
                }
                EqPlaybackEventKind::Promoted { identity } => {
                    assert!(!retired.is_empty());
                    assert!(contexts[0].is_none());
                    assert_eq!(contexts[1].as_ref().unwrap().0, *identity);
                    contexts[0] = contexts[1].take();
                    promoted.push(*identity);
                    player.ack_eq_event(event.key()).unwrap();
                }
                EqPlaybackEventKind::OutputRetired { proof } => {
                    assert_eq!(proof.output_epoch().get(), epoch);
                    assert!(proof.owner_joined());
                    assert!(
                        proof.output_released() && proof.sources_retired() && proof.cleanup_safe()
                    );
                    contexts = Default::default();
                    player.ack_eq_event(event.key()).unwrap();
                    got_output = true;
                }
            }
        }
        if snapshot.source_session == b && player.needs_successor() && c.is_none() {
            assert!(held_ticks == 5 && !retired.is_empty() && !promoted.is_empty());
            c = player
                .queue_successor(Some(&sources[2]), library.database_generation(), 1)
                .unwrap();
        }
        if c == Some(snapshot.source_session) && player.needs_successor() && !finished {
            player.queue_successor(None, 0, 0).unwrap();
            finished = true;
        }
        (got_output && snapshot.state == DeviceState::Ended).then_some(snapshot)
    });
    assert_eq!(ready_count, 3);
    assert_eq!(promoted.len(), 2);
    assert!(finished && held_ticks == 5);
    assert_eq!(end.played_position_frames, 2053);
    assert_eq!(end.submitted_content_frames, 9217);
    assert!(!player.eq_lifecycle_pending());
    assert!(player.workers_finished());
    let sessions = trace.sessions.lock().unwrap();
    assert_eq!(sessions.len(), 1);
    let stats = sessions[0].lock().unwrap();
    assert_eq!(stats.starts, 1);
    assert_eq!(stats.halts, 1);
    assert!(stats.closed);
    drop(stats);
    drop(sessions);
    player.request_close();
    drop(player);
    assert!(engine.join());
    drop(library); // Existing Drop joins the original SQL/import owners.
}

#[test]
fn rejected_task_does_not_forge_an_output_join() {
    let trace = Arc::new(output::Trace::default());
    let request = s::Request {
        stamp: crate::decoder_provider::Stamp {
            source_generation: 1,
            session: 1,
            output_epoch: 1,
            device_generation: 1,
            settings_revision: 1,
            track_segment: 1,
            handoff_ticket: 0,
            decode_generation: 1,
            membership_revision: 1,
            query_revision: 1,
        },
        settings: Default::default(),
        target: None,
        gain: 0.0,
        muted: false,
    };
    let (mut port, task) = s::serial::prepare(
        request,
        output::Factory {
            trace: trace.clone(),
            generation: 1,
        },
        output::signals(),
    )
    .unwrap();
    task.reject(s::Fault::Disconnected, true);
    let report = port.poll_retirement().unwrap().unwrap();
    assert!(!port.output_owner_joined());
    assert!(report.output_released && report.source_retired);
    assert!(trace.sessions.lock().unwrap().is_empty());
}
