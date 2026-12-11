// GPL-3.0-only. Generated sources and deterministic output, never a native endpoint.
use super::*;

// Preserve the exact review reproducers as before/after controls. Their source
// identities and failing test images remain in the sealed review packet.
include!("review_collection_logic_20261026.rs");
include!("review_collection_source_loss_20261026.rs");
include!("review_collection_owner_loop_20261026.rs");

fn unrelated_import(h: &mut Harness, name: &str) {
    let path = h._root.paths.root().join(name);
    wave(&path, 48000);
    let id = h.owner.library.try_import(&path).unwrap();
    until(|| {
        while h.owner.library.try_result().is_some() {}
        let p = h.owner.library.import_progress();
        (p.request_id == id && p.finished() && p.completion_fence).then_some(())
    });
    h.owner.queue_library_changed();
}

fn listed_track_one_source(h: &mut Harness) -> crate::worker::SourceId {
    // Queue startup can already own an automatic source catalog read. Finish
    // that exact request before issuing the legacy, explicit page request.
    while h.owner.maintenance.is_some() {
        let reply = until(|| h.owner.library.poll_source_result());
        h.owner.source_result(reply);
    }
    let previous = h.owner.view.sources.page_request;
    h.owner.list_sources(0);
    until(|| {
        let reply = h.owner.library.poll_source_result()?;
        h.owner.source_result(reply);
        (h.owner.view.sources.page_request > previous).then_some(())
    });
    h
        .owner
        .view
        .sources
        .page
        .as_ref()
        .unwrap()
        .sources
        .iter()
        .find(|s| s.path.ends_with("generated-1.wav"))
        .unwrap()
        .id
}

fn remove_track_one(h: &mut Harness) {
    let id = listed_track_one_source(h);
    h.owner
        .request_source_removal(id, h.owner.view.sources.page_request);
    let token = h.owner.view.sources.confirmation.as_ref().unwrap().token;
    h.owner.confirm_source_removal(token);
    let reply = until(|| h.owner.library.poll_source_result());
    h.owner.view.database_generation = h.owner.library.database_generation();
    h.owner.queue_library_changed();
    h.owner.refresh_page();
    h.owner.source_result(reply);
}

fn settle_loss(h: &mut Harness) {
    until(|| {
        h.owner.poll_retirement();
        h.tick();
        assert!(!h.owner.queues.halted, "{:?}", h.owner.view.error);
        (h.owner.queues.phase == Phase::Idle
            && h.owner.queues.commands.is_empty()
            && !h.owner.queues.library_dirty
            && h.owner.retiring.is_none())
        .then_some(())
    });
}

#[test]
fn repair_source_loss_playing_paused_stopped_and_later_explicit_play() {
    for control in [None, Some(Command::Pause), Some(Command::Stop)] {
        let mut h = Harness::new();
        let a = h.create("A", Some(1));
        h.queue(QueueCommand::Append {
            stamp: h.stamp(a),
            track: TrackId::new(2).unwrap(),
        });
        h.queue(QueueCommand::Select(a));
        h.send(Command::Play);
        h.settle();
        if let Some(c) = control {
            h.send(c);
            h.settle();
        }
        remove_track_one(&mut h);
        settle_loss(&mut h);
        assert_eq!(h.owner.view.queues.selected, Some(a));
        assert_eq!(h.owner.view.queues.target, None);
        assert_eq!(h.owner.view.playing, None);
        assert!(h.owner.playback.as_ref().is_none_or(|p| !matches!(
            p.snapshot().state,
            DeviceState::Playing | DeviceState::Draining
        )));
        h.send(Command::Play);
        h.settle();
        assert_eq!(h.owner.view.queues.target, Some(TrackId::new(2).unwrap()));
        assert_eq!(h.state().state, DeviceState::Playing);
        h.close();
    }
}

#[test]
fn repair_resume_read_refresh_retains_action_and_has_one_attempt() {
    for phase in [
        Phase::Cursor,
        Phase::Ordinal,
        Phase::Pin,
        Phase::ValidateCursor,
    ] {
        eprintln!("Repair refresh boundary {phase:?}");
        let mut h = Harness::new();
        let a = h.create("A", Some(1));
        h.queue(QueueCommand::Select(a));
        h.send(Command::Play);
        h.settle();
        h.send(Command::Pause);
        h.settle();
        h.send(Command::Play);
        let action = h.owner.action;
        until(|| {
            h.tick();
            h.owner
                .queues
                .waiting
                .is_some_and(|(_, p)| p == phase)
                .then_some(())
        });
        let operation = h.owner.queues.job.as_ref().unwrap().operation;
        unrelated_import(&mut h, "repair-import.wav");
        h.settle();
        assert_eq!(h.owner.action, action);
        assert_eq!(h.owner.view.queues.completed, operation);
        assert_eq!(h.owner.view.queues.target, Some(TrackId::new(1).unwrap()));
        assert_eq!(h.state().state, DeviceState::Playing);
        h.close();
    }
}

#[test]
fn repair_resume_refresh_second_invalidation_is_bounded_and_recoverable() {
    let mut h = Harness::new();
    let a = h.create("A", Some(1));
    h.queue(QueueCommand::Select(a));
    h.send(Command::Play);
    h.settle();
    h.send(Command::Pause);
    h.settle();
    h.send(Command::Play);
    until(|| {
        h.tick();
        h.owner
            .queues
            .waiting
            .is_some_and(|(_, p)| p == Phase::Cursor)
            .then_some(())
    });
    unrelated_import(&mut h, "repair-import-one.wav");
    until(|| {
        h.tick();
        h.owner
            .queues
            .waiting
            .is_some_and(|(_, p)| p == Phase::RefreshMember)
            .then_some(())
    });
    unrelated_import(&mut h, "repair-import-two.wav");
    h.settle();
    assert!(!h.owner.queues.halted);
    assert_eq!(h.owner.view.playing, None);
    assert!(h.owner.view.error.is_some());
    h.send(Command::Play);
    h.settle();
    assert_eq!(h.state().state, DeviceState::Playing);
    h.close();
}

#[test]
fn repair_resume_refresh_preserves_newer_pause_stop_and_play() {
    for control in 0..3 {
        let mut h = Harness::new();
        let a = h.create("A", Some(1));
        h.queue(QueueCommand::Select(a));
        h.send(Command::Play);
        h.settle();
        h.send(Command::Pause);
        h.settle();
        h.send(Command::Play);
        until(|| {
            h.tick();
            h.owner
                .queues
                .waiting
                .is_some_and(|(_, p)| p == Phase::Cursor)
                .then_some(())
        });
        unrelated_import(&mut h, "repair-superseded.wav");
        until(|| {
            h.tick();
            h.owner
                .queues
                .waiting
                .is_some_and(|(_, p)| p == Phase::RefreshMember)
                .then_some(())
        });
        h.send(match control {
            0 => Command::Pause,
            1 => Command::Stop,
            _ => Command::Play,
        });
        let latest = h.owner.shared.latest_action.load(Ordering::Acquire);
        h.settle();
        assert_eq!(h.owner.action, latest);
        assert_eq!(h.owner.shared.latest_action.load(Ordering::Acquire), latest);
        assert_eq!(
            h.state().state,
            match control {
                0 => DeviceState::Paused,
                1 => DeviceState::Stopped,
                _ => DeviceState::Playing,
            }
        );
        h.close();
    }
}

#[test]
fn repair_source_loss_preserves_later_explicit_controls() {
    for control in 0..3 {
        let mut h = Harness::new();
        let a = h.create("A", Some(1));
        h.queue(QueueCommand::Append {
            stamp: h.stamp(a),
            track: TrackId::new(2).unwrap(),
        });
        h.queue(QueueCommand::Select(a));
        h.send(Command::Play);
        h.settle();
        remove_track_one(&mut h);
        h.send(match control {
            0 => Command::Pause,
            1 => Command::Stop,
            _ => Command::Play,
        });
        settle_loss(&mut h);
        if control == 2 {
            assert_eq!(h.owner.view.queues.target, Some(TrackId::new(2).unwrap()));
            assert_eq!(h.state().state, DeviceState::Playing);
        } else {
            assert_eq!(h.owner.view.playing, None);
            assert!(h.owner.playback.as_ref().is_none_or(|p| !matches!(
                p.snapshot().state,
                DeviceState::Playing | DeviceState::Draining
            )));
        }
        h.close();
    }
}

#[test]
fn checkpoint_with_fresh_queue_stamp_reconciles_a_removed_playing_member() {
    let mut h = Harness::new();
    let queue = h.create("Checkpoint source", Some(1));
    h.queue(QueueCommand::Append {
        stamp: h.stamp(queue),
        track: TrackId::new(2).unwrap(),
    });
    h.queue(QueueCommand::Select(queue));
    h.send(Command::Play);
    h.settle();
    let starts = h.simulation.output_audit().2;
    assert_eq!(h.owner.view.playing, Some(TrackId::new(1).unwrap()));
    remove_track_one(&mut h);
    let fresh = h.sql(R::Summary(CollectionId::Queue(queue)), |response| match response {
        S::Summary(row) => row.view().stamp(),
        _ => panic!("Expected the original Queue summary"),
    });
    assert_eq!(fresh.library_revision, h.owner.library.database_generation());
    // A fresh Queue observation can overtake revalidation of the still-owned
    // track. Exercise the real Checkpoint refusal under that exact ordering.
    h.owner.queues.active = Some(fresh);
    h.owner.queues.library_dirty = false;
    h.owner.queues.catalog_dirty = false;
    h.owner.queues.checkpoint_due = true;
    until(|| {
        h.tick();
        h.owner.queues.waiting.filter(|(_, phase)| *phase == Phase::Checkpoint)
    });
    settle_loss(&mut h);
    assert_eq!(h.owner.view.playing, None);
    assert_eq!(h.owner.view.queues.target, None);
    assert!(h.owner.view.queues.last_retirement.is_some_and(|r| r.output_owner_joined));
    assert_eq!(h.simulation.output_audit().2, starts);
    h.close();
}

#[test]
fn repair_library_change_during_source_preparation_refreshes_original_member() {
    let mut h = Harness::new();
    let a = h.create("A", Some(1));
    h.queue(QueueCommand::Select(a));
    h.send(Command::Play);
    h.settle();
    h.send(Command::Pause);
    h.settle();
    h.send(Command::Play);
    until(|| {
        h.tick();
        (h.owner.queues.phase == Phase::Admit).then_some(())
    });
    unrelated_import(&mut h, "repair-preparation.wav");
    h.settle();
    assert_eq!(h.owner.view.queues.target, Some(TrackId::new(1).unwrap()));
    assert_eq!(h.state().state, DeviceState::Playing);
    h.close();
}

#[test]
fn repair_backend_membership_loss_revalidates_consumed_member_before_checkpoint() {
    for playing in [false, true] {
        let mut h = Harness::new();
        let a = h.create("A", Some(1));
        h.queue(QueueCommand::Append {
            stamp: h.stamp(a),
            track: TrackId::new(2).unwrap(),
        });
        h.queue(QueueCommand::Select(a));
        if playing {
            h.send(Command::Play);
            h.settle();
        }
        let id = listed_track_one_source(&mut h);
        let request = h.owner.next_request();
        h.owner
            .library
            .try_remove_source(id, Some(TrackId::new(1).unwrap()), request)
            .unwrap();
        let reply = until(|| h.owner.library.poll_source_result());
        assert!(matches!(
            reply.result,
            Ok(crate::worker::SourceResponse::Removed(_))
        ));
        // Model final pruning without the explicit-removal UI callback. The
        // same real pruning transaction clears all affected saved cursors.
        h.owner.queue_library_changed();
        until(|| {
            h.tick();
            (h.owner.queues.halted
                || (h.owner.queues.phase == Phase::Idle && !h.owner.queues.library_dirty))
                .then_some(())
        });
        assert!(!matches!(
            h.state().state,
            DeviceState::Playing | DeviceState::Draining
        ));
        eprintln!(
            "Backend source loss playing={playing}: halted={}, error={:?}",
            h.owner.queues.halted, h.owner.view.error
        );
        if !h.owner.queues.halted {
            assert_eq!(h.owner.view.queues.target, None);
            h.send(Command::Play);
            h.settle();
            assert_eq!(h.owner.view.queues.target, Some(TrackId::new(2).unwrap()));
        }
        h.close();
    }
}

#[test]
fn repair_source_loss_keeps_valid_consumed_successor_and_positive_position() {
    let mut h = Harness::new();
    let a = h.create("A", Some(1));
    h.queue(QueueCommand::Append {
        stamp: h.stamp(a),
        track: TrackId::new(2).unwrap(),
    });
    h.queue(QueueCommand::Select(a));
    h.send(Command::Play);
    h.settle();
    until(|| {
        h.simulation.credit.store(128, Ordering::Release);
        h.tick();
        h.owner
            .queues
            .current
            .filter(|m| m.track == TrackId::new(2).unwrap())
            .map(|_| ())
    });
    h.send(Command::Pause);
    let frame = until(|| {
        h.owner.poll_retirement();
        h.tick();
        let state = h.state();
        (state.state == DeviceState::Paused
            && state.output_stop_acknowledged
            && state.worker_completed)
            .then_some(state.position_frames)
    });
    h.settle();
    assert!(frame > 0);
    remove_track_one(&mut h);
    settle_loss(&mut h);
    assert_eq!(h.owner.view.queues.target, Some(TrackId::new(2).unwrap()));
    assert_eq!(h.state().state, DeviceState::Paused);
    assert_eq!(h.state().position_frames, frame);
    let saved = h.sql(R::Cursor(h.owner.queues.active.unwrap()), |r| match r {
        S::Cursor(c) => c.clone().unwrap(),
        _ => panic!(),
    });
    assert_eq!(saved.track, TrackId::new(2).unwrap());
    assert_eq!(saved.consumed_frames, frame);
    h.close();
}

#[test]
fn repair_resume_preparation_superseded_controls_complete_without_old_result() {
    for control in 0..3 {
        let mut h = Harness::new();
        let a = h.create("A", Some(1));
        h.queue(QueueCommand::Select(a));
        h.send(Command::Play);
        h.settle();
        h.send(Command::Pause);
        h.settle();
        h.send(Command::Play);
        until(|| {
            h.tick();
            (h.owner.queues.phase == Phase::Admit).then_some(())
        });
        h.send(match control {
            0 => Command::Pause,
            1 => Command::Stop,
            _ => Command::Play,
        });
        let latest = h.owner.action;
        let deadline = Instant::now() + Duration::from_secs(2);
        let settled = loop {
            h.tick();
            if h.owner.queues.phase == Phase::Idle && h.owner.queues.commands.is_empty() {
                break true;
            }
            if Instant::now() >= deadline {
                break false;
            }
            thread::sleep(Duration::from_millis(1));
        };
        let state = h.state().state;
        assert_eq!(h.owner.action, latest);
        eprintln!(
            "Superseded Resume preparation control={control}: settled={settled}, state={state:?}"
        );
        h.close();
        assert!(
            settled,
            "A cancelled original preparation cannot remain the queue completion fence"
        );
        assert_eq!(
            state,
            match control {
                0 => DeviceState::Paused,
                1 => DeviceState::Stopped,
                _ => DeviceState::Playing,
            }
        );
    }
}
