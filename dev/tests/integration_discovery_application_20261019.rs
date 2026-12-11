//! GPL-3.0-only. Cross-layer controls over existing isolated application fixtures.
use super::*;

#[test]
fn integration_alias_then_explicit_refresh_preserves_playing_and_paused_session() {
    use crate::settings::{
        MetadataSettings,
        metadata::{ArtistSelector, NativeFamily},
    };
    for paused in [false, true] {
        let sandbox = Sandbox::new("integration-alias-refresh");
        let path = sandbox.paths.root().join("original.wav");
        let alias = sandbox.paths.root().join("alias.wav");
        wave(&path, "Integration original", 48000, 2, 48000);
        fs::hard_link(&path, &alias).unwrap();
        let original_bytes = fs::read(&path).unwrap();
        let simulation = Arc::new(Simulation::default());
        let app = application(&sandbox, &simulation);
        let view = import(&app, &path, 1);
        wait_view(&app, |v| v.import.retired);
        let id = select(&app, &view, 0);
        mode_format(&app, ExclusiveFormat::Pcm16);
        command(&app, || Command::Play);
        admitted(&app, id);
        simulation.credit.store(64, Ordering::Release);
        wait_view(&app, |v| {
            v.playback.as_ref().unwrap().played_position_frames == 64
        });
        if paused {
            command(&app, || Command::Pause);
            wait_view(&app, |v| {
                v.playback
                    .as_ref()
                    .is_some_and(|p| p.worker_completed && p.output_stop_acknowledged)
            });
        }
        let before = app.snapshot().unwrap();
        let p = before.playback.as_ref().unwrap();
        assert!(before.playing_artist.is_empty());
        let draft = MetadataSettings {
            revision: 1,
            artist: vec![ArtistSelector {
                family: NativeFamily::RiffInfo,
                key: "INAM".into(),
                description: None,
            }]..MetadataSettings::default(),
        };
        app.try_save_metadata(draft, 1, 1).unwrap();
        wait_view(&app, |v| {
            v.metadata.saved.revision == 2 && !v.metadata.save_pending
        });
        command(&app, || Command::Import(alias.clone()));
        let added = wait_view(&app, |v| {
            v.import.request_id != before.import.request_id && v.import.retired
        });
        assert_eq!(
            (added.import.unchanged, added.import.errors, added.count),
            (1, 0, 1)
        );
        assert!(
            added.playing_artist.is_empty(),
            "An unchanged alias must not apply saved mapping 2"
        );
        assert_eq!(added.metadata.refresh.request_id, 0);
        command(&app, || Command::RefreshMetadata { saved_revision: 2 });
        let refreshed = wait_view(&app, |v| {
            v.metadata.refresh.request_id != 0
                && v.metadata.refresh.retired
                && v.playing_artist.as_ref() == "Integration original"
        });
        let q = refreshed.playback.as_ref().unwrap();
        assert_eq!(
            (
                refreshed.metadata.refresh.processed,
                refreshed.metadata.refresh.committed,
                refreshed.metadata.refresh.errors
            ),
            (1, 1, 0)
        );
        assert_eq!(
            (q.generation, q.source_session, refreshed.transport_epoch),
            (p.generation, p.source_session, before.transport_epoch)
        );
        assert_eq!(q.played_position_frames, p.played_position_frames);
        assert_eq!(refreshed.playing, Some(id));
        assert_eq!(
            q.state,
            if paused {
                DeviceState::Paused
            } else {
                DeviceState::Playing
            }
        );
        assert_eq!(simulation.attempts.lock().unwrap().len(), 1);
        assert_eq!(fs::read(&path).unwrap(), original_bytes);
        assert_eq!(fs::read(&alias).unwrap(), original_bytes);
        println!(
            "INTEGRATION alias paused={paused}: unchanged=1 refresh=1/1 position={} session={} generation={}",
            q.played_position_frames, q.source_session, q.generation
        );
        finish(app);
        assert!(
            simulation
                .records
                .lock()
                .unwrap()
                .iter()
                .all(|r| r.released)
        );
    }
}

#[test]
fn integration_failed_wake_pause_seek_keeps_consumed_identity_and_counters() {
    let sandbox = Sandbox::new("integration-wake-pause-seek");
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
    assert_eq!(
        live.submitted_content_frames + live.silent_frames,
        f.simulation.records.lock().unwrap()[0].submitted
    );
    assert!(
        f.owner
            .playback
            .as_ref()
            .unwrap()
            .description()
            .contains("48000")
    );
    f.owner.command(Command::Pause);
    let paused = receipt_retired(&mut f.owner);
    assert_eq!(
        (paused.source_session, paused.played_position_frames),
        (b, 64)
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
    f.owner.command(Command::Seek {
        seconds: 0.01,
        track: TrackId::new(2).unwrap(),
        generation: paused.generation,
        source_session: b,
    });
    f.owner.retries();
    let seek = f.owner.refresh_playback_snapshot().unwrap();
    assert_eq!(seek.state, DeviceState::Paused);
    assert_eq!(
        (
            seek.source_session,
            seek.position_frames,
            seek.played_position_frames
        ),
        (b, 480, 64)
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
    assert_eq!(f.simulation.records.lock().unwrap().len(), 1);
    assert_eq!(f.failures.load(Ordering::Acquire), 1);
    println!(
        "INTEGRATION wake/pause/seek: session={b} consumed=64 target=480 counters={counters:?} outputs=1"
    );
    boundary_close(f.owner);
}
