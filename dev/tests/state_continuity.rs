//! Generated source/original SQL/application/QueueDisplay composition only.
use super::super::*;
use super::queue_display::QueueDisplay;
use slint::Model;

#[test]
fn successor_presentation_drain_preserves_real_queue_offsets_without_follow_authority() {
    let mut h = Harness::with_default_processing(true);
    h.owner.enable_queue_boundary_runtime();
    let id = h.create("Drained display continuity", Some(1));
    h.queue(QueueCommand::Append { stamp: h.stamp(id), track: TrackId::new(2).unwrap() });
    h.queue(QueueCommand::Select(id));
    h.send(Command::Play);
    until(|| { h.tick(); h.owner.queues.current.map(|_| ()) });
    let old = h.owner.queues.current.unwrap();
    let display = QueueDisplay::new(h.app.collection_page_budget());
    project(&mut h, &display, id);
    let labels = (0..2).map(|r| display.row_data(r).unwrap().relative_number).collect::<Vec<_>>();
    assert_eq!(labels.iter().map(|s| s.as_str()).collect::<Vec<_>>(), ["0", "1"]);
    let mut openings = 0;
    until(|| {
        h.tick(); h.owner.publish();
        let snapshot = h.app.snapshot().unwrap();
        display.bind_observation(Some(h.stamp(id)), snapshot.queues.display_current(), snapshot.queues.current);
        if snapshot.playing == Some(TrackId::new(2).unwrap()) && snapshot.queues.current.is_none() {
            openings += 1;
            assert!(display.current_target().is_none(), "Retained A cannot create follow to A");
            assert!(display.row_data(old.ordinal as usize).unwrap().current);
            assert_eq!((0..2).map(|r| display.row_data(r).unwrap().relative_number).collect::<Vec<_>>(), labels);
        }
        snapshot.queues.current.filter(|m| m.track == TrackId::new(2).unwrap()).map(|_| ())
    });
    assert!(openings > 0);
    project(&mut h, &display, id);
    assert!(display.row_data(1).unwrap().current);
    assert_eq!(display.row_data(1).unwrap().relative_number.as_str(), "0");
    drop(display); h.close();
}

fn project(h: &mut Harness, display: &QueueDisplay, id: QueueId) {
    h.owner.publish();
    let snapshot = h.app.snapshot().unwrap();
    display.bind(Some(h.stamp(id)), snapshot.queues.display_current());
    while let Some((local, request)) = display.next() {
        h.app
            .try_collection_request(CollectionClient::QueueDisplay, local, request)
            .unwrap();
        let completion = until(|| {
            h.tick();
            h.owner.collection_tick();
            h.app.take_collection_completion()
        });
        assert_eq!(completion.client, CollectionClient::QueueDisplay);
        assert_eq!(completion.local_ticket, local);
        display.accept(local, completion.result.unwrap()).unwrap();
    }
    assert!(!display.busy());
    assert!(display.error().is_none());
}

fn paused_middle() -> (Harness, QueueId, CollectionMember) {
    let mut h = Harness::new();
    h.owner.enable_queue_boundary_runtime();
    let id = h.create("Continuity generated queue", Some(1));
    for track in [2, 3] {
        h.queue(QueueCommand::Append {
            stamp: h.stamp(id),
            track: TrackId::new(track).unwrap(),
        });
    }
    h.queue(QueueCommand::Select(id));
    let middle = CollectionMember {
        track: TrackId::new(2).unwrap(),
        ordinal: 1,
    };
    h.queue(QueueCommand::PlayMember {
        stamp: h.stamp(id),
        member: middle,
    });
    until(|| {
        h.simulation.credit.store(128, Ordering::Release);
        h.tick();
        (h.owner.view.queues.current == Some(middle)).then_some(())
    });
    h.simulation.credit.store(0, Ordering::Release);
    h.send(Command::Pause);
    h.settle();
    (h, id, middle)
}

#[test]
fn continuity_central_start_retains_consumed_display_until_replacement_all_origins() {
    for origin in 0..3 {
        let (mut h, id, middle) = paused_middle();
        if origin == 1 {
            h.send(Command::Stop);
            h.settle();
        } else if origin == 2 {
            h.send(Command::Play);
            h.settle();
            until(|| {
                h.simulation.credit.store(128, Ordering::Release);
                h.tick();
                (h.state().state == DeviceState::Ended && !h.owner.view.queues.busy).then_some(())
            });
            h.simulation.credit.store(0, Ordering::Release);
            // Adopt Queue repeat only after genuine final EOF. Off/One would
            // replay the last member; Queue deliberately restarts at member 1.
            h.preferences(settings::RepeatMode::Queue, false);
        }
        let consumed = h.owner.view.queues.current.unwrap();
        assert_eq!(
            consumed,
            if origin == 2 {
                CollectionMember {
                    track: TrackId::new(3).unwrap(),
                    ordinal: 2,
                }
            } else {
                middle
            }
        );
        let display = QueueDisplay::new(h.app.collection_page_budget());
        project(&mut h, &display, id);
        assert!(display.row_data(consumed.ordinal as usize).unwrap().current);
        let before = (0..3)
            .map(|row| display.row_data(row).unwrap().relative_number)
            .collect::<Vec<_>>();
        if origin != 2 {
            assert_eq!(
                before.iter().map(|s| s.as_str()).collect::<Vec<_>>(),
                ["-1", "0", "1"]
            );
        }
        h.send(Command::TrackedPlayPause {
            pause: false,
            expected_epoch: h.owner.epoch,
            predecessor: None,
        });
        let mut publications = 0;
        until(|| {
            h.tick();
            h.owner.publish();
            let snapshot = h.app.snapshot().unwrap();
            assert_eq!(snapshot.queues.selected, Some(id));
            assert_eq!(
                snapshot.queues.display_current(),
                Some(consumed),
                "origin={origin} phase={:?}",
                h.owner.queues.phase
            );
            publications += 1;
            (!snapshot.queues.busy && h.owner.queues.commands.is_empty()).then_some(())
        });
        assert!(publications > 1);
        assert_eq!(
            h.owner.queues.current, None,
            "Display retention must not invent runtime consumption"
        );
        project(&mut h, &display, id);
        assert_eq!(
            (0..3)
                .map(|row| display.row_data(row).unwrap().relative_number)
                .collect::<Vec<_>>(),
            before
        );
        let admitted = h.owner.queues.candidate.unwrap();
        if origin == 2 {
            assert_eq!(admitted.track, TrackId::new(1).unwrap());
            assert!(
                !display.row_data(0).unwrap().current,
                "Prepared restart must not highlight early"
            );
        }
        until(|| {
            h.simulation.credit.store(128, Ordering::Release);
            h.tick();
            (h.owner.queues.current == Some(admitted)).then_some(())
        });
        h.simulation.credit.store(0, Ordering::Release);
        project(&mut h, &display, id);
        assert!(h.owner.view.queues.retained_current.is_none());
        assert!(display.row_data(admitted.ordinal as usize).unwrap().current);
        assert_eq!(
            display
                .row_data(admitted.ordinal as usize)
                .unwrap()
                .relative_number
                .as_str(),
            "0"
        );
        drop(display);
        h.close();
    }
}

#[test]
fn continuity_held_start_controls_and_membership_retire_display_without_runtime_proof() {
    for control in 0..6 {
        let (mut h, id, old) = paused_middle();
        h.send(Command::Play);
        h.settle();
        h.owner.publish();
        assert_eq!(h.owner.view.queues.current, None);
        assert_eq!(h.owner.view.queues.display_current(), Some(old));
        // An exact old fact never survives a changed membership publication.
        let mut changed = h.owner.view.queues.clone();
        Arc::make_mut(&mut changed.rows)
            .iter_mut()
            .find(|row| matches!(row.stamp.id, CollectionId::Queue(q) if q == id))
            .unwrap()
            .stamp
            .revision += 1;
        assert_eq!(changed.display_current(), None);
        match control {
            0 => h.send(Command::Pause),
            1 => h.send(Command::Stop),
            2 => h.owner.shared.closing.store(true, Ordering::Release),
            3 => h.send(Command::Next),
            4 => h.send(Command::Queue(QueueCommand::PlayMember {
                stamp: h.stamp(id),
                member: old,
            })),
            _ => h.owner.queue_library_changed(),
        }
        h.owner.publish();
        assert_eq!(h.owner.view.queues.display_current(),
            if matches!(control, 3 | 4) { Some(old) } else { None }, "control={control}");
        if control != 2 {
            h.settle();
            h.owner.publish();
            assert_eq!(
                h.owner.view.queues.display_current(),
                if matches!(control, 3 | 4) { Some(old) } else { None },
                "Only accepted same-Queue display continuity survives: control={control}"
            );
        }
        h.close();
    }
}
