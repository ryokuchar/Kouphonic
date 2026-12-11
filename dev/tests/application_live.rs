//! Actual root library/serial Probe/SQL authority, synthetic executable-root data.
//! This control opens no endpoint, UI, optional runtime or private music.
#![cfg(windows)]
use kouphonic::{
    decoder_provider as p,
    import::ImportStatus,
    import_source,
    metadata::technical::{self, Probe as _},
    playback::{app_engine, session},
    query::TrackId,
    storage::AppPaths,
    worker::{LibraryResult, LibraryWorker, SourceId, SourceResponse},
};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    time::{Duration, Instant},
};
#[path = "support/application_live_output.rs"]
mod output;
// Notification callback controls run as root-library unit tests. Re-including
// the private adapter here would bind cfg(test) hooks to the external normal
// library, whose public Output trait deliberately has no diagnostic methods.
pub use kouphonic::{pcm, playback, settings};
struct Fixture {
    root: PathBuf,
    paths: AppPaths,
    path: PathBuf,
    bytes: Vec<u8>,
}
impl Fixture {
    fn new() -> Self {
        Self::frames(64)
    }
    fn frames(frames: u32) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let parent = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .join("application-live-fixtures");
        std::fs::create_dir_all(&parent).unwrap();
        let root = parent.join(format!(
            "{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&root).unwrap();
        let executable = root.join("Kouphonic.exe");
        std::fs::write(&executable, b"synthetic installation identity").unwrap();
        let paths = AppPaths::from_executable(&executable).unwrap();
        let path = root.join("synthetic-f64.renamed");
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
            bytes.extend((f64::from(i) / 256.0 - 0.25).to_le_bytes());
        }
        std::fs::write(&path, &bytes).unwrap();
        Self {
            root,
            paths,
            path,
            bytes,
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let parent = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .join("application-live-fixtures");
        assert!(self.root.is_absolute() && self.root.parent() == Some(parent.as_path()));
        std::fs::remove_dir_all(&self.root).unwrap();
    }
}
fn until<T>(mut get: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(v) = get() {
            return v;
        }
        assert!(Instant::now() < deadline, "Original owner did not finish");
        std::thread::sleep(Duration::from_millis(1));
    }
}
#[test]
fn application_root_probe_import_source_and_live_sql_membership_authority() {
    let f = Fixture::new();
    let library = LibraryWorker::start(f.paths.clone()).unwrap();
    let proof = library.playback_authority();
    let mut engine = app_engine::start(
        proof.clone(),
        p::OptionalRuntime::unavailable("Synthetic no-runtime control"),
    )
    .unwrap();
    let probe = engine.handle().probe();
    library.install_technical_probe(probe.clone()).unwrap();
    let observation = import_source::identify(&f.path).unwrap();
    let inspection = p::inspect(observation.clone(), Default::default()).unwrap();
    let expected = session::source::facts(&observation, &inspection).unwrap();
    drop(inspection);
    assert_eq!(
        probe.probe(&observation, &AtomicBool::new(false)).unwrap(),
        expected
    );
    let request = library.try_import(&f.path).unwrap();
    let progress = until(|| {
        let p = library.import_progress();
        (p.request_id == request && p.finished() && p.completion_fence).then_some(p)
    });
    assert_eq!(progress.status, ImportStatus::Completed, "{progress:?}");
    assert_eq!(progress.errors, 0);
    assert_eq!(progress.committed, 1);
    assert_eq!(progress.text_unavailable, 1);
    let track = TrackId::new(1).unwrap();
    library.try_source(track, 11).unwrap();
    let source = until(|| match library.try_result() {
        Some(LibraryResult::Source {
            request_id: 11,
            source,
            ..
        }) => Some(source.unwrap()),
        Some(LibraryResult::Terminated(e)) => panic!("{e}"),
        _ => None,
    });
    assert_eq!(source.technical.as_ref(), &expected);
    assert_eq!(source.duration_frames, Some(64));
    assert_eq!(source.technical.stream.native, technical::Native::F64);
    assert!(
        source.title.is_empty() && source.artist.is_empty(),
        "Unavailable text cannot invent a complete selected tag value"
    );
    assert_eq!(
        proof.check(track, &expected).unwrap(),
        library.database_generation()
    );
    let mut wrong = expected.clone();
    wrong.stream.total_frames = Some(65);
    assert!(proof.check(track, &wrong).is_err());
    library
        .try_remove_source(SourceId::new(1).unwrap(), Some(track), 12)
        .unwrap();
    let removal = until(|| library.poll_source_result());
    match removal.result.unwrap() {
        SourceResponse::Removed(r) => assert!(!r.watched_track_available),
        _ => panic!("Expected removal"),
    }
    assert!(
        proof.check(track, &expected).is_err(),
        "Last membership removal must revoke retained source authority"
    );
    assert_eq!(
        std::fs::read(&f.path).unwrap(),
        f.bytes,
        "Library removal cannot change music input"
    );
    library.request_shutdown();
    engine.request_close();
    library.shutdown().unwrap();
    assert!(engine.join());
    assert!(!proof.available());
}

fn imported(library: &LibraryWorker, f: &Fixture) -> kouphonic::worker::LibrarySource {
    imported_track(library, f, 1)
}
fn imported_track(
    library: &LibraryWorker,
    f: &Fixture,
    track: i64,
) -> kouphonic::worker::LibrarySource {
    let id = library.try_import(&f.path).unwrap();
    until(|| {
        let p = library.import_progress();
        (p.request_id == id && p.finished() && p.completion_fence).then_some(p)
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
fn application_continuous_held_successor_drains_a_before_recoverable_interruption() {
    static QUERIES: AtomicU64 = AtomicU64::new(0);
    use kouphonic::{
        decoder_provider::Stamp,
        playback::{output_policy, session::engine::Input},
        settings::audio::AudioSettings,
    };
    struct Held(output::Factory);
    impl session::OutputFactory for Held {
        type Device = output::Device;
        fn successor_plan(
            previous: &output_policy::Decision,
            source: output_policy::Source,
            _: &kouphonic::decoder_core::Cancellation,
        ) -> session::Result<output_policy::Decision> {
            // Simulate a synchronous provider-side endpoint query which has no
            // forced I/O deadline. The real owner must return before engine join.
            QUERIES.fetch_add(1, Ordering::Release);
            std::thread::sleep(Duration::from_millis(300));
            previous.successor(source).map_err(Into::into)
        }
        fn open(
            self,
            spec: kouphonic::pcm::StreamSpec,
            settings: AudioSettings,
            cancel: &session::Cancellation,
        ) -> Result<session::Opened<Self::Device>, session::OpenFailure> {
            session::OutputFactory::open(self.0, spec, settings, cancel)
        }
    }
    let a = Fixture::frames(4093);
    let b = Fixture::frames(3071);
    let library = LibraryWorker::start(a.paths.clone()).unwrap();
    let mut engine = app_engine::start_with_output::<Held>(
        library.playback_authority(),
        p::OptionalRuntime::unavailable("Synthetic held query"),
    )
    .unwrap();
    library
        .install_technical_probe(engine.handle().probe())
        .unwrap();
    let sources = [
        imported_track(&library, &a, 1),
        imported_track(&library, &b, 2),
    ];
    let input = |index: usize| Input {
        track: sources[index].anchor.id().get() as u64,
        observation: import_source::identify(&sources[index].path).unwrap(),
        facts: sources[index].technical.as_ref().clone(),
        request: session::Request {
            stamp: Stamp {
                source_generation: index as u64 + 1,
                session: 1,
                output_epoch: 10,
                device_generation: 10,
                settings_revision: 1,
                track_segment: index as u64 + 10,
                handoff_ticket: index as u64,
                decode_generation: index as u64 + 1,
                membership_revision: library.database_generation(),
                query_revision: 1,
            },
            settings: AudioSettings::default(),
            target: None,
            gain: 0.01,
            muted: false,
        },
    };
    let trace = std::sync::Arc::new(output::Trace::default());
    trace.buffer_frames.store(512, Ordering::Release);
    let receipt = engine
        .handle()
        .start_continuous(
            input(0),
            Held(output::Factory {
                trace: trace.clone(),
                generation: 10,
            }),
            output::signals(),
        )
        .unwrap();
    assert!(receipt.notification_error.is_none());
    let mut port = receipt.port;
    until(|| {
        while port.take_ready().is_some() {}
        (port.applied() && port.cursor().source_frame >= 512).then_some(())
    });
    port.continue_with(Some(input(1))).unwrap();
    let start = Instant::now();
    let report = until(|| {
        while port.take_ready().is_some() {}
        port.poll_retirement().unwrap()
    });
    assert!(
        start.elapsed() >= Duration::from_millis(300),
        "No fabricated query completion"
    );
    assert!(report.reusable(), "{report:?}");
    assert_eq!(QUERIES.load(Ordering::Acquire), 1);
    use kouphonic::playback::typed_transport::Error::{Canceled, HandoffNotReady};
    assert!(
        matches!(report.decoder, Some(session::Fault::Transport(HandoffNotReady)))
            || (matches!(report.decoder, None | Some(session::Fault::Transport(Canceled)))
                && matches!(
                    report.output.as_ref().map(|failure| &failure.primary),
                    Some(session::Fault::Transport(HandoffNotReady))
                )),
        "{report:?}"
    );
    assert!(report.cursor.ended);
    assert_eq!(report.cursor.identity.unwrap().source_generation, 1);
    assert_eq!(report.cursor.source_frame, 4093);
    let sessions = trace.sessions.lock().unwrap();
    assert_eq!(sessions.len(), 1);
    let stats = sessions[0].lock().unwrap();
    assert_eq!(stats.starts, 1);
    assert_eq!(stats.halts, 1);
    assert!(stats.closed);
    let expected: Vec<_> = a.bytes[44..]
        .as_chunks::<8>()
        .0
        .iter()
        .map(|bytes| f64::from_le_bytes(*bytes) * 0.01)
        .collect();
    assert_eq!(&stats.samples[..expected.len()], expected);
    drop(stats);
    drop(sessions);
    drop(port);
    library.request_shutdown();
    engine.request_close();
    library.shutdown().unwrap();
    assert!(engine.join());
    for fixture in [&a, &b] {
        assert_eq!(std::fs::read(&fixture.path).unwrap(), fixture.bytes);
    }
}
#[test]
fn application_continuous_empty_predecessor_reports_capacity_without_starting_successor() {
    empty_predecessor_decision(0, false);
}
#[test]
fn application_continuous_empty_without_successor_finishes_without_capacity_error() {
    empty_predecessor_decision(1, false);
}
#[test]
fn application_continuous_empty_waits_for_actual_finish_after_ready() {
    empty_predecessor_decision(1, true);
}
#[test]
fn application_continuous_empty_actual_next_after_ready_still_refuses_capacity() {
    empty_predecessor_decision(0, true);
}
#[test]
fn application_continuous_empty_stop_while_waiting_for_decision_joins() {
    empty_predecessor_decision(2, true);
}
#[test]
fn application_continuous_empty_close_while_waiting_for_decision_joins() {
    empty_predecessor_decision(3, true);
}
fn empty_predecessor_decision(decision: u8, after_ready: bool) {
    use kouphonic::{
        decoder_provider::Stamp, playback::session::engine::Input, settings::audio::AudioSettings,
    };
    let a = Fixture::frames(0);
    let b = Fixture::frames(64);
    let library = LibraryWorker::start(a.paths.clone()).unwrap();
    let mut engine = app_engine::start_with_output::<output::Factory>(
        library.playback_authority(),
        p::OptionalRuntime::unavailable("Synthetic empty continuous source"),
    )
    .unwrap();
    library
        .install_technical_probe(engine.handle().probe())
        .unwrap();
    let sources = [
        imported_track(&library, &a, 1),
        imported_track(&library, &b, 2),
    ];
    let input = |index: usize| {
        let source = &sources[index];
        Input {
            track: source.anchor.id().get() as u64,
            observation: import_source::identify(&source.path).unwrap(),
            facts: source.technical.as_ref().clone(),
            request: session::Request {
                stamp: Stamp {
                    source_generation: index as u64 + 1,
                    session: 1,
                    output_epoch: 10,
                    device_generation: 10,
                    settings_revision: 1,
                    track_segment: index as u64 + 10,
                    handoff_ticket: index as u64,
                    decode_generation: index as u64 + 1,
                    membership_revision: library.database_generation(),
                    query_revision: 1,
                },
                settings: AudioSettings::default(),
                target: None,
                gain: 0.0,
                muted: false,
            },
        }
    };
    let trace = std::sync::Arc::new(output::Trace::default());
    let receipt = engine
        .handle()
        .start_continuous(
            input(0),
            output::Factory {
                trace: trace.clone(),
                generation: 10,
            },
            output::signals(),
        )
        .unwrap();
    assert!(receipt.notification_error.is_none());
    let mut port = receipt.port;
    if after_ready {
        // Ready may precede the SQL successor decision. No native Start is
        // authorized by merely owning a continuation channel.
        until(|| port.take_ready());
    }
    match decision {
        0 => {
            port.continue_with(Some(input(1))).unwrap();
        }
        1 => {
            port.continue_with(None).unwrap();
        }
        2 => port.request_stop().unwrap(),
        3 => engine.request_close(),
        _ => unreachable!(),
    }
    let report = until(|| {
        while port.take_ready().is_some() {}
        port.poll_retirement().unwrap()
    });
    assert!(report.reusable(), "{report:?}");
    if decision == 0 {
        assert!(matches!(
            report.decoder,
            Some(session::Fault::Transport(
                kouphonic::playback::typed_transport::Error::HandoffCapacity
            ))
        ));
    } else if decision == 1 {
        assert!(report.decoder.is_none(), "{report:?}");
    } else {
        assert!(
            report.decoder.is_none()
                || matches!(
                    report.decoder,
                    Some(session::Fault::Transport(
                        kouphonic::playback::typed_transport::Error::Canceled
                    ))
                ),
            "{report:?}"
        );
    }
    if decision < 2 {
        assert!(report.output.is_none(), "{report:?}");
        assert!(report.cursor.ended);
        assert_eq!(report.cursor.identity.unwrap().source_generation, 1);
    } else {
        let output = report.output.as_ref().expect("pending output was canceled");
        assert!(
            matches!(
                output.primary,
                session::Fault::Transport(kouphonic::playback::typed_transport::Error::Canceled)
            ),
            "{report:?}"
        );
        assert!(output.cleanup.is_none() && output.close.is_none());
        // Source EOF was already verified before Ready. Its retired cursor may
        // retain ended=true; the explicit canceled output and zero submissions
        // must not be misreported as a successful consumed-output completion.
        assert_eq!(report.submissions.content, 0);
    }
    assert_eq!(report.cursor.source_frame, 0);
    let sessions = trace.sessions.lock().unwrap();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].lock().unwrap().starts, 0);
    assert!(sessions[0].lock().unwrap().samples.is_empty());
    drop(sessions);
    drop(port);
    library.request_shutdown();
    engine.request_close();
    library.shutdown().unwrap();
    assert!(engine.join());
    for fixture in [&a, &b] {
        assert_eq!(std::fs::read(&fixture.path).unwrap(), fixture.bytes);
    }
}
#[test]
fn application_continuous_different_rates_preserve_rational_combined_count() {
    use kouphonic::{
        decoder_provider::Stamp, playback::session::engine::Input, settings::audio::AudioSettings,
    };
    let a = Fixture::frames(4093);
    let mut b = Fixture::frames(3071);
    let mut c = Fixture::frames(2053);
    for (fixture, rate) in [(&mut b, 44100u32), (&mut c, 32000u32)] {
        fixture.bytes[24..28].copy_from_slice(&rate.to_le_bytes());
        fixture.bytes[28..32].copy_from_slice(&(rate * 16).to_le_bytes());
        std::fs::write(&fixture.path, &fixture.bytes).unwrap();
    }
    let library = LibraryWorker::start(a.paths.clone()).unwrap();
    let mut engine = app_engine::start_with_output::<output::Factory>(
        library.playback_authority(),
        p::OptionalRuntime::unavailable("Synthetic rate/phase integration"),
    )
    .unwrap();
    library
        .install_technical_probe(engine.handle().probe())
        .unwrap();
    let sources = [
        imported_track(&library, &a, 1),
        imported_track(&library, &b, 2),
        imported_track(&library, &c, 3),
    ];
    let settings = AudioSettings::default();
    let input = |index: usize| {
        let source = &sources[index];
        Input {
            track: source.anchor.id().get() as u64,
            observation: import_source::identify(&source.path).unwrap(),
            facts: source.technical.as_ref().clone(),
            request: session::Request {
                stamp: Stamp {
                    source_generation: index as u64 + 1,
                    session: 1,
                    output_epoch: 10,
                    device_generation: 10,
                    settings_revision: 1,
                    track_segment: index as u64 + 10,
                    handoff_ticket: index as u64,
                    decode_generation: index as u64 + 1,
                    membership_revision: library.database_generation(),
                    query_revision: 1,
                },
                settings,
                target: None,
                gain: 0.01,
                muted: false,
            },
        }
    };
    let trace = std::sync::Arc::new(output::Trace::default());
    trace.buffer_frames.store(512, Ordering::Release);
    let receipt = engine
        .handle()
        .start_continuous(
            input(0),
            output::Factory {
                trace: trace.clone(),
                generation: 10,
            },
            output::signals(),
        )
        .unwrap();
    assert!(receipt.notification_error.is_none());
    let mut port = receipt.port;
    port.continue_with(Some(input(1))).unwrap();
    let mut third = false;
    let mut final_decision = false;
    let report = until(|| {
        while port.take_ready().is_some() {}
        let cursor = port.cursor();
        if cursor.identity.is_some_and(|i| i.source_generation == 2) && !third {
            port.continue_with(Some(input(2))).unwrap();
            third = true;
        }
        if cursor.identity.is_some_and(|i| i.source_generation == 3) && !final_decision {
            port.continue_with(None).unwrap();
            final_decision = true;
        }
        port.poll_retirement().unwrap()
    });
    assert!(
        report.reusable() && report.decoder.is_none() && report.output.is_none(),
        "{report:?}"
    );
    assert!(third && final_decision && report.cursor.ended);
    assert_eq!(report.cursor.source_frame, 2053);
    // Independent integer arithmetic: one floor of the exact combined rational
    // duration, rather than the sum of separately rounded track durations.
    let denominator = 44100u128 * 32000;
    let numerator = 4093 * denominator + 3071 * 48000 * 32000 + 2053 * 48000 * 44100;
    assert_eq!(numerator / denominator, 10515);
    assert_eq!(
        u128::from(report.cursor.physical_frame),
        numerator / denominator,
        "No padding/drop/duplicate and no per-track rounding reset in the retained physical ledger"
    );
    let sessions = trace.sessions.lock().unwrap();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].lock().unwrap().starts, 1);
    assert_eq!(sessions[0].lock().unwrap().halts, 1);
    drop(sessions);
    drop(port);
    library.request_shutdown();
    engine.request_close();
    library.shutdown().unwrap();
    assert!(engine.join());
    for f in [&a, &b, &c] {
        assert_eq!(std::fs::read(&f.path).unwrap(), f.bytes);
    }
}
#[test]
fn application_continuous_three_tracks_keep_one_output_and_consumed_identity() {
    use kouphonic::playback::{
        decoder::DecoderFormat,
        device::{DevicePlayback, DeviceState, EndpointPolicy},
    };
    let a = Fixture::frames(4093);
    let mut b = Fixture::frames(3071);
    let mut c = Fixture::frames(2053);
    for (fixture, bias) in [(&mut b, 0.03125), (&mut c, -0.0625)] {
        for bytes in fixture.bytes[44..].as_chunks_mut::<8>().0 {
            *bytes = (f64::from_le_bytes(*bytes) + bias).to_le_bytes();
        }
        std::fs::write(&fixture.path, &fixture.bytes).unwrap();
    }
    let library = LibraryWorker::start(a.paths.clone()).unwrap();
    let mut engine = app_engine::start_with_output::<output::Factory>(
        library.playback_authority(),
        p::OptionalRuntime::unavailable("P5h synthetic absent runtime"),
    )
    .unwrap();
    library
        .install_technical_probe(engine.handle().probe())
        .unwrap();
    let sources = [
        imported_track(&library, &a, 1),
        imported_track(&library, &b, 2),
        imported_track(&library, &c, 3),
    ];
    let trace = std::sync::Arc::new(output::Trace::default());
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
    player.enable_continuous();
    player.set_gain(0.01).unwrap();
    let format = DecoderFormat {
        sample_rate: 48000,
        channels: 2,
        bits_per_sample: 64,
        total_frames: 4093,
    };
    let generation = player
        .play_source(&sources[0], format, library.database_generation(), 1)
        .unwrap();
    let first = player.snapshot().source_session;
    let second = player
        .queue_successor(Some(&sources[1]), library.database_generation(), 1)
        .unwrap()
        .unwrap();
    assert_eq!(
        player.snapshot().source_session,
        first,
        "Candidate admission is not consumption"
    );
    let mut third = None;
    let mut finished = false;
    let end = until(|| {
        let snapshot = player.snapshot();
        assert!(
            snapshot.failure.is_none(),
            "{snapshot:?} {:?}",
            player.failure_detail()
        );
        assert_eq!(
            snapshot.generation, generation,
            "Continuous handoff retains output epoch"
        );
        if snapshot.source_session == second && player.needs_successor() && third.is_none() {
            third = player
                .queue_successor(Some(&sources[2]), library.database_generation(), 1)
                .unwrap();
        }
        if third == Some(snapshot.source_session) && player.needs_successor() && !finished {
            player.queue_successor(None, 0, 0).unwrap();
            finished = true;
        }
        (snapshot.state == DeviceState::Ended).then_some(snapshot)
    });
    assert_eq!(end.source_session, third.unwrap());
    assert_eq!(end.played_position_frames, 2053);
    assert!(end.output_stop_acknowledged && end.worker_completed && finished);
    let sessions = trace.sessions.lock().unwrap();
    assert_eq!(sessions.len(), 1);
    let stats = sessions[0].lock().unwrap();
    assert_eq!(stats.starts, 1);
    assert_eq!(
        stats.halts, 1,
        "Only final retirement may halt the retained output"
    );
    let expected: Vec<_> = [&a, &b, &c]
        .into_iter()
        .flat_map(|f| {
            f.bytes[44..]
                .as_chunks::<8>()
                .0
                .iter()
                .map(|b| f64::from_le_bytes(*b) * 0.01)
        })
        .collect();
    assert_eq!(&stats.samples[..expected.len()], expected);
    for boundary in [4093, 4093 + 3071] {
        assert!(
            stats
                .writes
                .iter()
                .any(|(start, frames)| *start < boundary && *start + *frames as u64 > boundary),
            "One native write must span each nonaligned join"
        );
    }
    drop(stats);
    drop(sessions);
    drop(player);
    library.request_shutdown();
    engine.request_close();
    library.shutdown().unwrap();
    assert!(engine.join());
    for f in [&a, &b, &c] {
        assert_eq!(std::fs::read(&f.path).unwrap(), f.bytes);
    }
}
#[test]
fn application_notification_stops_at_consumed_cursor_and_only_explicit_resume_reopens() {
    use kouphonic::playback::{
        decoder::DecoderFormat,
        device::{DevicePlayback, DeviceState, EndpointPolicy},
    };
    let f = Fixture::frames(256);
    let library = LibraryWorker::start(f.paths.clone()).unwrap();
    let mut engine = app_engine::start_with_output::<output::Factory>(
        library.playback_authority(),
        p::OptionalRuntime::unavailable("Synthetic notification control"),
    )
    .unwrap();
    library
        .install_technical_probe(engine.handle().probe())
        .unwrap();
    let source = imported(&library, &f);
    let trace = std::sync::Arc::new(output::Trace::default());
    trace.notification_after.store(16, Ordering::Release);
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
    player.set_gain(0.1).unwrap();
    player
        .play_source(
            &source,
            DecoderFormat {
                sample_rate: 48000,
                channels: 2,
                bits_per_sample: 64,
                total_frames: 256,
            },
            library.database_generation(),
            1,
        )
        .unwrap();
    let lost = until(|| {
        let s = player.snapshot();
        (s.state == DeviceState::DeviceLost).then_some(s)
    });
    assert_eq!(lost.played_position_frames, 16);
    assert!(lost.worker_completed && lost.output_stop_acknowledged);
    assert!(player.failure_detail().unwrap().contains("DeviceChanged"));
    for _ in 0..8 {
        assert_eq!(player.snapshot().state, DeviceState::DeviceLost);
    }
    assert_eq!(
        trace.sessions.lock().unwrap().len(),
        1,
        "Notification never auto resumes"
    );
    player.resume().unwrap();
    until(|| {
        let s = player.snapshot();
        assert!(s.failure.is_none(), "{s:?}");
        (s.state == DeviceState::Ended).then_some(())
    });
    let sessions = trace.sessions.lock().unwrap();
    assert_eq!(sessions.len(), 2);
    assert_eq!(
        sessions[1].lock().unwrap().samples[0],
        (32.0 / 256.0 - 0.25) * 0.1
    );
    drop(sessions);
    drop(player);
    library.request_shutdown();
    engine.request_close();
    library.shutdown().unwrap();
    assert!(engine.join());
}
#[test]
fn application_facade_f64_gain_and_cached_sql_proof_use_actual_root_path() {
    use kouphonic::{
        pcm,
        playback::{
            decoder::DecoderFormat,
            device::{DevicePlayback, DeviceState, EndpointPolicy},
        },
        settings::audio::AudioSettings,
    };
    let f = Fixture::new();
    let library = LibraryWorker::start(f.paths.clone()).unwrap();
    let proof = library.playback_authority();
    let mut engine = app_engine::start_with_output::<output::Factory>(
        proof.clone(),
        p::OptionalRuntime::unavailable("Synthetic no-runtime control"),
    )
    .unwrap();
    library
        .install_technical_probe(engine.handle().probe())
        .unwrap();
    let source = imported(&library, &f);
    let trace = std::sync::Arc::new(output::Trace::default());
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
    let mut settings = AudioSettings::default();
    settings.config.force_f64 = true;
    player.capture_settings(settings).unwrap();
    player.set_gain(0.1).unwrap();
    let before = proof.proof_queries();
    let generation = player
        .play_source(
            &source,
            DecoderFormat {
                sample_rate: 48000,
                channels: 2,
                bits_per_sample: 64,
                total_frames: 64,
            },
            library.database_generation(),
            1,
        )
        .unwrap();
    let ended = until(|| {
        let v = player.snapshot();
        assert!(v.failure.is_none(), "{v:?}");
        (v.state == DeviceState::Ended).then_some(v)
    });
    assert_eq!(ended.played_position_frames, 64);
    assert!(ended.output_stop_acknowledged && ended.worker_completed);
    assert_eq!(player.applied_revision(), Some((generation, 1)));
    assert_eq!(
        proof.proof_queries(),
        before + 1,
        "Unchanged DB generation must not issue SQL per PCM block/lease/render call"
    );
    let sessions = trace.sessions.lock().unwrap();
    assert_eq!(sessions.len(), 1);
    let stats = sessions[0].lock().unwrap();
    assert!(stats.closed && stats.started);
    assert_eq!(stats.revision, 1);
    assert_eq!(stats.precision, pcm::Precision::F64);
    let expected = (0..128)
        .map(|i| (f64::from(i) / 256.0 - 0.25) * 0.1)
        .collect::<Vec<_>>();
    assert_eq!(&stats.samples[..128], expected);
    assert_eq!(trace.active.load(Ordering::Acquire), 0);
    drop(stats);
    drop(sessions);
    drop(player);
    library.request_shutdown();
    engine.request_close();
    library.shutdown().unwrap();
    assert!(engine.join());
}

#[test]
fn application_facade_queued_resume_resolves_final_halt_cursor_and_fresh_settings() {
    use kouphonic::{
        playback::{
            decoder::DecoderFormat,
            device::{DevicePlayback, DeviceState, EndpointPolicy},
        },
        settings::audio::AudioSettings,
    };
    let f = Fixture::new();
    let library = LibraryWorker::start(f.paths.clone()).unwrap();
    let mut engine = app_engine::start_with_output::<output::Factory>(
        library.playback_authority(),
        p::OptionalRuntime::unavailable("Synthetic no-runtime control"),
    )
    .unwrap();
    library
        .install_technical_probe(engine.handle().probe())
        .unwrap();
    let source = imported(&library, &f);
    let trace = std::sync::Arc::new(output::Trace::default());
    trace.hold.store(true, Ordering::Release);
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
    let release = output::Release(trace.clone());
    player.set_gain(1.0).unwrap();
    player
        .play_source(
            &source,
            DecoderFormat {
                sample_rate: 48000,
                channels: 2,
                bits_per_sample: 64,
                total_frames: 64,
            },
            library.database_generation(),
            1,
        )
        .unwrap();
    until(|| (player.snapshot().played_position_frames == 16).then_some(()));
    player.pause().unwrap();
    until(|| trace.entered.load(Ordering::Acquire).then_some(()));
    assert_eq!(
        engine.handle().probe().probe(
            &import_source::identify(&f.path).unwrap(),
            &AtomicBool::new(false)
        ),
        Err(technical::ProbeError::Busy),
        "Retiring output cannot block a safe Busy reply or run another provider probe"
    );
    let mut saved = AudioSettings {
        revision: 2,
        ..AudioSettings::default()
    };
    saved.config.force_f64 = true;
    player.capture_settings(saved).unwrap();
    let resumed = player.resume().unwrap();
    assert_eq!(
        trace.sessions.lock().unwrap().len(),
        1,
        "Queued Resume cannot acquire another output while old Stop is held"
    );
    trace.release.store(true, Ordering::Release);
    let end = until(|| {
        let v = player.snapshot();
        assert!(v.failure.is_none(), "{v:?}");
        (v.state == DeviceState::Ended).then_some(v)
    });
    assert_eq!(end.played_position_frames, 64);
    assert_eq!(player.applied_revision(), Some((resumed, 2)));
    let sessions = trace.sessions.lock().unwrap();
    assert_eq!(sessions.len(), 2);
    assert!(sessions[0].lock().unwrap().closed);
    let second = sessions[1].lock().unwrap();
    assert_eq!(second.revision, 2);
    assert_eq!(
        second.samples[0],
        48.0 / 256.0 - 0.25,
        "Resume must start at the final consumed source frame 24, not earlier observed frame 16"
    );
    drop(second);
    drop(sessions);
    drop(release);
    drop(player);
    library.request_shutdown();
    engine.request_close();
    library.shutdown().unwrap();
    assert!(engine.join());
}

#[test]
fn application_probe_is_busy_during_setup_before_source_open() {
    use kouphonic::playback::{
        decoder::DecoderFormat,
        device::{DevicePlayback, DeviceState, EndpointPolicy},
    };
    let f = Fixture::new();
    let library = LibraryWorker::start(f.paths.clone()).unwrap();
    let mut engine = app_engine::start_with_output::<output::Factory>(
        library.playback_authority(),
        p::OptionalRuntime::unavailable("Synthetic no-runtime control"),
    )
    .unwrap();
    library
        .install_technical_probe(engine.handle().probe())
        .unwrap();
    let source = imported(&library, &f);
    let trace = std::sync::Arc::new(output::Trace::default());
    trace.hold_setup.store(true, Ordering::Release);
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
    let release = output::Release(trace.clone());
    player
        .play_source(
            &source,
            DecoderFormat {
                sample_rate: 48000,
                channels: 2,
                bits_per_sample: 64,
                total_frames: 64,
            },
            library.database_generation(),
            1,
        )
        .unwrap();
    until(|| trace.setup_entered.load(Ordering::Acquire).then_some(()));
    let observation = import_source::identify(&f.path).unwrap();
    assert_eq!(
        engine
            .handle()
            .probe()
            .probe(&observation, &AtomicBool::new(false)),
        Err(technical::ProbeError::Busy)
    );
    player.pause().unwrap();
    trace.release.store(true, Ordering::Release);
    let paused = until(|| {
        let v = player.snapshot();
        assert!(v.failure.is_none(), "{v:?}");
        (v.state == DeviceState::Paused).then_some(v)
    });
    assert!(paused.output_stop_acknowledged && paused.worker_completed);
    assert!(player.applied_revision().is_none());
    assert!(trace.sessions.lock().unwrap().is_empty());
    assert_eq!(
        engine
            .handle()
            .probe()
            .probe(&observation, &AtomicBool::new(false))
            .unwrap(),
        source.technical.as_ref().clone()
    );
    drop(release);
    drop(player);
    library.request_shutdown();
    engine.request_close();
    library.shutdown().unwrap();
    assert!(engine.join());
}

#[test]
#[ignore = "Explicitly authorized silent native Shared control; no endpoint/default/volume changes"]
fn application_native_shared_silent_current_root_without_ffmpeg() {
    use kouphonic::{
        playback::{
            decoder::DecoderFormat,
            device::{DevicePlayback, DeviceState, EndpointPolicy, OpenRequest, OutputMode},
        },
        settings::audio::AudioSettings,
    };
    let f = Fixture::frames(96_000);
    let library = LibraryWorker::start(f.paths.clone()).unwrap();
    let runtime = p::OptionalRuntime::unavailable("Native Shared control without optional FFmpeg");
    let mut engine = app_engine::start(library.playback_authority(), runtime.clone()).unwrap();
    library
        .install_technical_probe(engine.handle().probe())
        .unwrap();
    let source = imported(&library, &f);
    let mut player = DevicePlayback::new_for_application(
        engine.handle(),
        OpenRequest {
            mode: OutputMode::Shared,
            endpoint: EndpointPolicy::Default,
            exclusive_format: None,
        },
    )
    .unwrap();
    let mut settings = AudioSettings::default();
    settings.config.force_f64 = true;
    player.capture_settings(settings).unwrap();
    player.set_gain(0.0).unwrap();
    let generation = player
        .play_source(
            &source,
            DecoderFormat {
                sample_rate: 48000,
                channels: 2,
                bits_per_sample: 64,
                total_frames: 96_000,
            },
            library.database_generation(),
            1,
        )
        .unwrap();
    let ready = until(|| {
        let v = player.snapshot();
        assert!(v.failure.is_none(), "{v:?} {:?}", player.failure_detail());
        (v.state == DeviceState::Playing).then_some(v)
    });
    let output = ready.output.as_ref().unwrap().clone();
    let description = player.description();
    let end = until(|| {
        let v = player.snapshot();
        assert!(v.failure.is_none(), "{v:?} {:?}", player.failure_detail());
        (v.state == DeviceState::Ended).then_some(v)
    });
    assert_eq!(end.played_position_frames, 96_000);
    assert!(end.output_stop_acknowledged && end.worker_completed);
    assert_eq!(player.applied_revision(), Some((generation, 1)));
    assert!(!runtime.available());
    assert_eq!(std::fs::read(&f.path).unwrap(), f.bytes);
    println!(
        "{}",
        serde_json::json!({"control":"actual root typed facade/native Shared","requested_mode":"Shared","actual_mode":format!("{:?}",output.actual_mode),"endpoint_id":output.endpoint_id,"rate":output.format.sample_rate,"channels":output.format.channels,"mask":output.format.channel_mask,"container_bits":output.format.container_bits,"valid_bits":output.format.valid_bits,"encoding":format!("{:?}",output.format.encoding),"buffer_frames":output.buffer_frames,"period_frames":output.period_frames,"description":description.as_ref(),"source_frames":96_000,"consumed_source_frames":end.played_position_frames,"app_gain":0.0,"optional_runtime_available":runtime.available(),"output_released":end.output_stop_acknowledged,"task_completed":end.worker_completed,"endpoint_volume":"unchanged; not remeasured","physical_speakers_or_acoustics":"not verified"})
    );
    drop(player);
    library.request_shutdown();
    engine.request_close();
    library.shutdown().unwrap();
    assert!(engine.join());
}

#[test]
fn review_replacement_after_pause_seek_keeps_new_playing_intent() {
    use kouphonic::playback::{
        decoder::DecoderFormat,
        device::{DevicePlayback, DeviceState, EndpointPolicy},
    };
    let f = Fixture::new();
    let library = LibraryWorker::start(f.paths.clone()).unwrap();
    let mut engine = app_engine::start_with_output::<output::Factory>(
        library.playback_authority(),
        p::OptionalRuntime::unavailable("Reviewer absent-runtime control"),
    )
    .unwrap();
    library
        .install_technical_probe(engine.handle().probe())
        .unwrap();
    let source = imported(&library, &f);
    let trace = std::sync::Arc::new(output::Trace::default());
    trace.hold.store(true, Ordering::Release);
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
    let release = output::Release(trace.clone());
    let format = DecoderFormat {
        sample_rate: 48000,
        channels: 2,
        bits_per_sample: 64,
        total_frames: 64,
    };
    player
        .play_source(&source, format, library.database_generation(), 1)
        .unwrap();
    until(|| (player.snapshot().played_position_frames == 16).then_some(()));
    player.pause().unwrap();
    until(|| trace.entered.load(Ordering::Acquire).then_some(()));
    trace.release.store(true, Ordering::Release);
    until(|| (player.snapshot().state == DeviceState::Paused).then_some(()));
    let old_session = player.snapshot().source_session;
    player
        .play_source(&source, format, library.database_generation(), 1)
        .unwrap();
    until(|| (player.snapshot().state == DeviceState::Playing).then_some(()));
    assert_ne!(player.snapshot().source_session, old_session);
    player.seek(32).unwrap();
    let settled = until(|| {
        let v = player.snapshot();
        (v.state != DeviceState::StoppingIO && v.state != DeviceState::Opening).then_some(v)
    });
    let expected_playing_intent = settled.state != DeviceState::Paused;
    println!(
        "REVIEW replacement_seek_state={:?} requested={:?} consumed={} sessions={}",
        settled.state,
        settled.requested_position_frames,
        settled.played_position_frames,
        trace.sessions.lock().unwrap().len()
    );
    drop(release);
    drop(player);
    library.request_shutdown();
    engine.request_close();
    library.shutdown().unwrap();
    assert!(engine.join());
    assert!(
        expected_playing_intent,
        "Playing replacement incorrectly inherited prior source's paused intent"
    );
}

#[test]
fn review_unknown_duration_becomes_known_after_consumed_eof() {
    use kouphonic::playback::{
        decoder::DecoderFormat,
        device::{DevicePlayback, DeviceState, EndpointPolicy},
    };
    let mut f = Fixture::new();
    // Exact independently retained CC0 MPEG fixture; its Info frame was removed.
    f.bytes = include_bytes!(
        "fixtures/decoder-regressions/review-unknown.mp3"
    )
    .to_vec();
    std::fs::write(&f.path, &f.bytes).unwrap();
    let library = LibraryWorker::start(f.paths.clone()).unwrap();
    let mut engine = app_engine::start_with_output::<output::Factory>(
        library.playback_authority(),
        p::OptionalRuntime::unavailable("Reviewer absent-runtime control"),
    )
    .unwrap();
    library
        .install_technical_probe(engine.handle().probe())
        .unwrap();
    let source = imported(&library, &f);
    assert_eq!(source.duration_frames, None, "Unknown fixture precondition");
    let trace = std::sync::Arc::new(output::Trace::default());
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
    player
        .play_source(
            &source,
            DecoderFormat {
                sample_rate: 44100,
                channels: 2,
                bits_per_sample: 32,
                total_frames: 0,
            },
            library.database_generation(),
            1,
        )
        .unwrap();
    let end = until(|| {
        let v = player.snapshot();
        assert!(v.failure.is_none(), "{v:?}");
        (v.state == DeviceState::Ended).then_some(v)
    });
    println!(
        "REVIEW unknown_duration={:?} consumed={} ended={:?}",
        end.duration_frames, end.played_position_frames, end.state
    );
    assert_eq!(
        end.played_position_frames, 34560,
        "Retained exact reference frame count"
    );
    drop(player);
    library.request_shutdown();
    engine.request_close();
    library.shutdown().unwrap();
    assert!(engine.join());
    assert_eq!(
        end.duration_frames,
        Some(34560),
        "Verified consumed EOF should establish live presentation total"
    );
}

include!("playback_failure_live.rs");
