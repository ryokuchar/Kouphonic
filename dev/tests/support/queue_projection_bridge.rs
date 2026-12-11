//! Narrow current-source bridge in the existing registered library test target.
//! Real QueueDisplay, leaf generated Slint row, original SQL/application fixtures;
//! no root MainWindow, native window, alternate DB or audio endpoint.
slint::slint! {
    import { QueueTrackRow } from "../../../src/queue_types.slint";
    export { QueueTrackRow } from "../../../src/queue_types.slint";
    // Force generation of the exported row representation; never instantiate
    // or show this type-only component.
    export component QueueProjectionTypes inherits Window {
        in property <[QueueTrackRow]> rows;
    }
}
#[path = "../../../src/ui/queue_presentation.rs"]
mod queue_presentation;
macro_rules! library_fixture_tests { ($($item:item)*) => { $($item)* }; }
#[path = "../../../src/ui/queue_display.rs"]
mod queue_display;

#[path = "../state_continuity.rs"]
mod continuity_tests;

#[test]
fn paused_next_consumed_current_marker_recovers_only_after_resume_consumption() {
    use super::*;
    use slint::Model;

    fn project(h: &mut Harness, display: &queue_display::QueueDisplay, id: QueueId) {
        // Same input contract as CollectionsBinding: consumed current, never target.
        display.bind(Some(h.stamp(id)), h.owner.view.queues.current);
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
            assert!(completion.admission.is_none());
            display.accept(local, completion.result.unwrap()).unwrap();
        }
        assert!(!display.busy());
        assert!(display.error().is_none());
    }
    fn cut(h: &mut Harness, display: &queue_display::QueueDisplay, name: &str) {
        let s = h.state();
        eprintln!(
            "PAUSED_NEXT cut={name} target={:?} current={:?} generation={} source_session={} clock={} consumed_frame={} control_frame={} candidate={:?} admitted={:?} labels={:?}",
            h.owner.view.queues.target,
            h.owner.view.queues.current,
            s.generation,
            s.source_session,
            s.clock_available,
            s.played_position_frames,
            s.position_frames,
            h.owner.queues.candidate,
            h.owner.queues.target,
            display.number_labels(),
        );
    }
    let mut h = Harness::new();
    // Synthetic Owner construction is deliberately legacy by default. Select
    // the shipping Queue/SQL/decoder activation route for this composed case.
    h.owner.enable_queue_boundary_runtime();
    let id = h.create("Paused Next consumed marker", Some(1));
    h.queue(QueueCommand::Append {
        stamp: h.stamp(id),
        track: TrackId::new(2).unwrap(),
    });
    h.queue(QueueCommand::Select(id));
    let membership = h.stamp(id);
    h.send(Command::Play);
    h.settle();
    let a = CollectionMember {
        track: TrackId::new(1).unwrap(),
        ordinal: 0,
    };
    let b = CollectionMember {
        track: TrackId::new(2).unwrap(),
        ordinal: 1,
    };
    until(|| {
        h.simulation.credit.store(128, Ordering::Release);
        h.tick();
        let s = h.state();
        (s.clock_available
            && s.played_position_frames > 0
            && h.owner.view.queues.current == Some(a))
        .then_some(())
    });
    h.simulation.credit.store(0, Ordering::Release);
    assert!(
        h.owner
            .playback
            .as_ref()
            .unwrap()
            .boundary_handle()
            .unwrap()
            .enabled()
    );
    h.send(Command::Pause);
    h.settle();
    until(|| {
        h.tick();
        let s = h.state();
        (s.state == DeviceState::Paused && s.worker_completed && s.output_stop_acknowledged)
            .then_some(())
    });
    let a_state = h.state();
    let budget = h.app.collection_page_budget();
    let display = queue_display::QueueDisplay::new(budget.clone());
    project(&mut h, &display, id);
    assert_eq!(display.row_count(), 2);
    assert!(display.row_data(0).unwrap().current);
    assert_eq!(display.row_data(0).unwrap().relative_number.as_str(), "0");
    assert_eq!(display.row_data(1).unwrap().relative_number.as_str(), "1");
    let rows = [display.row_data(0).unwrap(), display.row_data(1).unwrap()];
    let used_slots = budget.metrics().used_slots;
    cut(&mut h, &display, "A-consumed-paused");
    h.preferences(settings::RepeatMode::One, false);
    h.send(Command::Next);
    h.settle();
    let target = h.owner.queues.target.unwrap();
    let ready = until(|| {
        h.tick();
        let status = h.owner.playback.as_ref().unwrap().target_status(target);
        (status
            == crate::playback::device::TargetStatus::Ready {
                frame: 0,
                desired: DesiredState::Paused,
            })
        .then_some(status)
    });
    let b_paused = h.state();
    assert_eq!(b_paused.state, DeviceState::Paused);
    assert_ne!(target.source_session, a_state.source_session);
    assert_eq!(b_paused.source_session, target.source_session);
    assert_eq!(b_paused.played_position_frames, 0);
    assert_eq!(b_paused.position_frames, 0);
    assert_eq!(h.owner.view.queues.target, Some(b.track));
    assert_eq!(h.owner.queues.candidate, Some(b));
    assert_eq!(h.owner.view.queues.current, None);
    project(&mut h, &display, id);
    assert!(display.number_labels().is_empty());
    for row in 0..2 {
        assert!(!display.row_data(row).unwrap().current);
        assert!(display.row_data(row).unwrap().relative_number.is_empty());
    }
    eprintln!("PAUSED_NEXT exact_target_status={ready:?}");
    cut(&mut h, &display, "B-ready-paused-unconsumed");
    h.send(Command::Play);
    h.settle();
    until(|| {
        h.simulation.credit.store(128, Ordering::Release);
        h.tick();
        let s = h.state();
        (s.state == DeviceState::Playing
            && s.clock_available
            && s.played_position_frames > 0
            && s.source_session == target.source_session
            && h.owner.view.queues.current == Some(b))
        .then_some(())
    });
    h.simulation.credit.store(0, Ordering::Release);
    assert!(
        h.owner
            .playback
            .as_ref()
            .unwrap()
            .boundary_handle()
            .unwrap()
            .enabled()
    );
    project(&mut h, &display, id);
    assert_eq!(display.row_data(0).unwrap().relative_number.as_str(), "-1");
    assert_eq!(display.row_data(1).unwrap().relative_number.as_str(), "0");
    assert!(display.row_data(1).unwrap().current);
    cut(&mut h, &display, "B-resumed-consumed");
    h.send(Command::Pause);
    h.settle();
    until(|| {
        h.tick();
        let s = h.state();
        (s.state == DeviceState::Paused && s.worker_completed && s.output_stop_acknowledged)
            .then_some(())
    });
    project(&mut h, &display, id);
    assert_eq!(h.owner.view.queues.current, Some(b));
    assert_eq!(display.row_data(0).unwrap().relative_number.as_str(), "-1");
    assert_eq!(display.row_data(1).unwrap().relative_number.as_str(), "0");
    assert!(display.row_data(1).unwrap().current);
    assert_eq!(h.stamp(id), membership);
    assert_eq!(h.owner.view.queues.selected, Some(id));
    assert_eq!(
        h.owner.view.queues.rows.len(),
        1,
        "No Temporary Queue replacement"
    );
    assert_eq!(budget.metrics().used_slots, used_slots);
    for (index, old) in rows.iter().enumerate() {
        let row = display.row_data(index).unwrap();
        assert_eq!(
            row.token, old.token,
            "Current-only changes retain original page authority"
        );
        assert_eq!(row.title.as_str().as_ptr(), old.title.as_str().as_ptr());
    }
    cut(&mut h, &display, "B-consumed-paused-again");
    drop(rows);
    drop(display);
    assert_eq!(budget.metrics().used_slots, 0);
    h.app.begin_collection_close();
    assert!(h.app.collection_close_ready());
    h.close();
    eprintln!("PAUSED_NEXT original Application Close and owner cleanup completed");
}
