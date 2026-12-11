//! GPL-3.0-only. Only the two open integration controls, generated inputs/fake output.
use super::*;

fn wait_for(mut predicate: impl FnMut() -> bool) {
    let start = Instant::now();
    while !predicate() {
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "supplement owner boundary timed out"
        );
        thread::yield_now();
    }
}

#[test]
fn in01_real_application_closing_retains_stale_refresh_through_final_snapshot() {
    use crate::import::{ImportIssue, ImportStatus, integration_closing_hooks as hooks};
    use crate::settings::{
        MetadataSettings,
        metadata::{ArtistSelector, NativeFamily},
    };
    for mode in [1, 2, 3] {
        let sandbox = Sandbox::new("in01-actual-closing");
        let music = sandbox.paths.root().join("music");
        fs::create_dir(&music).unwrap();
        for name in ["a.wav", "b.wav"] {
            wave(&music.join(name), "Original", 48000, 2, 64);
        }
        let originals = [
            fs::read(music.join("a.wav")).unwrap(),
            fs::read(music.join("b.wav")).unwrap(),
        ];
        let mut owner = super::super::tests::owner(&sandbox);
        let frontend = Application {
            shared: owner.shared.clone(),
            owner: None,
        };
        owner.command(Command::Import(music.clone()));
        wait_for(|| {
            owner.library.import_progress().request_id != 0
                && owner.library.import_progress().retired
        });
        assert_eq!(
            (
                owner.library.import_progress().committed,
                owner.library.import_progress().errors
            ),
            (2, 0)
        );
        let draft = MetadataSettings {
            revision: 1,
            artist: vec![ArtistSelector {
                family: NativeFamily::RiffInfo,
                key: "INAM".into(),
                description: None,
            }]..MetadataSettings::default(),
        };
        frontend.try_save_metadata(draft, 1, 77).unwrap();
        wait_for(|| {
            owner.metadata_save_tick();
            owner.view.metadata.saved.revision == 2 && !owner.view.metadata.save_pending
        });
        let gate = hooks::gate();
        let hold = gate.arm();
        hooks::configure(mode);
        owner.command(Command::RefreshMetadata { saved_revision: 2 });
        wait_for(|| gate.reached.load(Ordering::Acquire));
        owner.metadata_tick();
        owner.publish();
        let before = frontend.snapshot().unwrap();
        let request = before.metadata.refresh.request_id;
        assert!(request != 0 && !before.metadata.refresh.retired);
        assert!(!hooks::error_seen());
        let (_, control) = owner.library.import_test_owners();
        let shared = owner.shared.clone();
        let observer = thread::spawn(move || {
            wait_for(|| {
                shared.snapshot.lock().unwrap().state == ApplicationState::Closing
                    && control.refresh_progress().retired
            });
            let closing = shared.snapshot.lock().unwrap().clone();
            let before_result = control.refresh_progress();
            assert!(!hooks::error_seen());
            drop(hold); // The real SQL result or successful reply is withheld until Closing + scanner retirement.
            (closing, before_result)
        });
        frontend.request_close();
        owner.run(); // Actual production Closing loop, joins and final publication.
        let (closing, before_result) = observer.join().unwrap();
        let final_worker = owner.library.metadata_refresh_progress();
        let final_app = frontend.snapshot().unwrap();
        assert_eq!(final_app.state, ApplicationState::Closed);
        assert!(final_app.shutdown_error.is_none() && final_app.library_failure.is_none());
        assert_eq!(
            (final_worker.request_id, final_worker.retired),
            (request, true)
        );
        let acknowledged = if mode == 2 { 2 } else { 0 };
        assert_eq!(
            (final_worker.processed, final_worker.committed),
            (acknowledged, acknowledged)
        );
        if mode != 3 {
            assert!(hooks::error_seen());
            assert_eq!(
                (
                    final_worker.status,
                    final_worker.last_issue,
                    final_worker.errors
                ),
                (ImportStatus::Failed, ImportIssue::Database, 1)
            );
        } else {
            assert!(!hooks::error_seen());
            assert_eq!(
                (
                    final_worker.status,
                    final_worker.last_issue,
                    final_worker.errors
                ),
                (ImportStatus::Cancelled, ImportIssue::None, 0)
            );
        }
        assert_eq!(closing.metadata.refresh.request_id, request);
        assert_eq!(final_app.metadata.refresh.request_id, request);
        // Diagnostic assertion: reproduce the discovered disagreement, not a repaired-behavior regression pass.
        assert!(!closing.metadata.refresh.retired && !final_app.metadata.refresh.retired);
        assert_eq!(
            final_app.metadata.refresh.status,
            before.metadata.refresh.status
        );
        assert_eq!(
            final_app.metadata.refresh.errors,
            before.metadata.refresh.errors
        );
        assert_eq!(
            (
                final_app.metadata.refresh.processed,
                final_app.metadata.refresh.committed
            ),
            (
                before.metadata.refresh.processed,
                before.metadata.refresh.committed
            )
        );
        assert_eq!(owner.library.metrics().open_files, 0);
        assert_eq!(owner.library.metrics().factory_filenames, 0);
        println!(
            "IN01 mode={mode} request={request}: before={:?}; closing={:?}; scanner_before_result={before_result:?}; final_worker={final_worker:?}; final_metadata={:?}; final_import={:?}; error={:?}; shutdown_error={:?}",
            before.metadata.refresh,
            closing.metadata.refresh,
            final_app.metadata.refresh,
            final_app.import,
            final_app.error,
            final_app.shutdown_error
        );
        frontend.join().unwrap();
        drop(owner);
        let db = crate::database::Database::open(sandbox.paths.clone()).unwrap();
        let summary = db.metadata_summary().unwrap().unwrap();
        let durable = if mode == 1 {
            0
        } else if mode == 2 {
            2
        } else {
            1
        };
        assert_eq!(
            (summary.status, summary.processed, summary.committed),
            (4, durable, durable)
        );
        for (index, expected_mapping) in (if mode == 1 {
            [1, 1]
        } else if mode == 2 {
            [2, 2]
        } else {
            [2, 1]
        })
        .into_iter()
        .enumerate()
        {
            let details = db
                .metadata_details(TrackId::new(index as i64 + 1).unwrap(), 0, None)
                .unwrap()
                .unwrap();
            assert_eq!(details.applied_mapping_revision, Some(expected_mapping));
        }
        db.close().unwrap();
        assert_eq!(fs::read(music.join("a.wav")).unwrap(), originals[0]);
        assert_eq!(fs::read(music.join("b.wav")).unwrap(), originals[1]);
        println!(
            "IN01 mode={mode}: original owners joined; durable Interrupted prefix={durable}/{durable}, acknowledged={acknowledged}/{acknowledged}, source bytes retained"
        );
    }
}

#[test]
fn corrected_joint_wake_failure_pause_seek_preserves_identity_counters_and_status() {
    let sandbox = Sandbox::new("integration-wake-pause-seek-corrected");
    let mut f = receipt_pair(&sandbox);
    receipt_started(&f);
    let b = receipt_prepared(&mut f);
    receipt_drive(&f.simulation, 8193 + 64);
    let live = boundary_wait(&mut f.owner, |s| {
        s.source_session == b && s.played_position_frames == 64
    });
    assert_eq!(f.owner.view.playing, Some(TrackId::new(2).unwrap()));
    assert_eq!(
        live.silent_frames,
        live.starvation_frames + live.padding_frames
    );
    assert!(f.owner.view.audio.active_source.contains("48000"));
    f.owner.command(Command::Pause);
    let paused = receipt_retired(&mut f.owner);
    assert_eq!(
        (
            paused.source_session,
            paused.position_frames,
            paused.played_position_frames
        ),
        (b, 64, 64)
    );
    assert_eq!(
        paused.submitted_content_frames + paused.silent_frames,
        f.simulation.records.lock().unwrap()[0].submitted
    );
    let counters = (
        paused.submitted_content_frames,
        paused.silent_frames,
        paused.starvation_frames,
        paused.padding_frames,
    );
    let description = f.owner.view.audio.active_source.clone();
    assert_eq!(
        description,
        f.owner.playback.as_ref().unwrap().description()
    );
    assert!(description.starts_with("Output released; no decoder/render plan is active."));
    f.owner.command(Command::Seek {
        seconds: 0.01,
        track: TrackId::new(2).unwrap(),
        generation: paused.generation,
        source_session: b,
    });
    f.owner.retries();
    let seek = f.owner.refresh_playback_snapshot().unwrap();
    assert_eq!(seek.state, DeviceState::Paused);
    assert_eq!(seek.requested_position_frames, Some(480));
    assert_eq!(
        (
            seek.source_session,
            seek.position_frames,
            seek.played_position_frames
        ),
        (b, 64, 64)
    );
    assert_eq!(
        (
            seek.submitted_content_frames,
            seek.silent_frames,
            seek.starvation_frames,
            seek.padding_frames
        ),
        counters
    );
    assert_eq!(f.owner.view.playing, Some(TrackId::new(2).unwrap()));
    assert_eq!(f.owner.view.playing_title.as_ref(), "Receipt B");
    assert_eq!(f.owner.view.audio.active_source, description);
    assert_eq!(f.simulation.records.lock().unwrap().len(), 1);
    assert_eq!(f.failures.load(Ordering::Acquire), 1);
    let output = f.simulation.clone();
    f.owner.playback_factory = Some(Box::new(move |engine, request| {
        create_playback(output.clone(), engine, request)
    }));
    f.owner.command(Command::Play);
    let resumed = boundary_wait(&mut f.owner, |s| {
        s.state == DeviceState::Playing && s.requested_position_frames.is_none()
    });
    assert_eq!((resumed.source_session, resumed.position_frames), (b, 480));
    assert_ne!(resumed.generation, seek.generation);
    assert_eq!(f.owner.view.playing_title.as_ref(), "Receipt B");
    assert_eq!(
        f.owner.view.audio.active_source,
        f.owner.playback.as_ref().unwrap().description()
    );
    assert!(f.owner.view.audio.active_source.contains("48000"));
    assert_eq!(f.simulation.records.lock().unwrap().len(), 2);
    assert!(f.simulation.records.lock().unwrap()[0].released);
    f.simulation.credit.store(64, Ordering::Release);
    let consumed = boundary_wait(&mut f.owner, |s| s.played_position_frames == 544);
    assert_eq!(consumed.source_session, b);
    assert_eq!(
        consumed.silent_frames,
        consumed.starvation_frames + consumed.padding_frames
    );
    f.owner.command(Command::Pause);
    let retired = receipt_retired(&mut f.owner);
    assert_eq!(
        (retired.source_session, retired.played_position_frames),
        (b, 544)
    );
    assert_eq!(
        retired.submitted_content_frames + retired.silent_frames,
        f.simulation.records.lock().unwrap()[1].submitted
    );
    println!(
        "CORRECTED JOINT session={b}: paused origin/consumed=64/64 requested=480; counters={counters:?}; explicit Resume origin=480 initial_consumed={} then consumed=544; outputs=2, first released; live/released status lifecycle correct",
        resumed.played_position_frames
    );
    boundary_close(f.owner);
    assert!(
        f.simulation
            .records
            .lock()
            .unwrap()
            .iter()
            .all(|r| r.released)
    );
}
