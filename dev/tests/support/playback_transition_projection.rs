// GPL-3.0-only. Allocation requests on the original facade caller only.
use super::*;
fn observe_allocations<T>(action: impl FnOnce() -> T) -> (T, (u64, u64)) {
    let (result, requests, requested_bytes) = crate::performance_support::allocations(action);
    (result, (requests, requested_bytes))
}
#[test]
fn consumed_promotion_moves_one_projection_and_preserves_exact_gapless_pcm() {
    let mut h = Harness::new(&[4093, 3071]);
    h.player.enable_continuous();
    h.trace.consumption_ceiling.store(4109, Ordering::Release);
    let a = h.admit(0, 0, DesiredState::Playing, 1);
    h.ready(a);
    let b = h
        .player
        .queue_successor(Some(&h.sources[1]), h.library.database_generation(), 1)
        .unwrap()
        .unwrap();
    // Observe the fake device, leaving facade promotion unpolled.
    until(|| {
        let records = h.trace.sessions.lock().unwrap();
        (records[0].lock().unwrap().consumed >= 4109).then_some(())
    });
    let (without_publish, with_publish, clone_cost, description_cost) = {
        let mut state = h.player.state.lock().unwrap();
        let State {
            live,
            snapshot,
            selected,
            description,
            endpoint,
            eq_hooks,
            ..
        } = &mut *state;
        let live = live.as_mut().unwrap();
        live.poll_ready(snapshot, endpoint, selected, eq_hooks)
            .unwrap();
        let cursor = until(|| {
            let cursor = live.port.cursor();
            (cursor.identity.is_some_and(|id| id.source_generation == b)
                && cursor.source_frame == 16)
                .then_some(cursor)
        });
        assert_eq!(cursor.identity.unwrap().source_generation, b);
        assert_eq!(cursor.source_frame, 16);
        let predecessor = live.selection.clone();
        let candidate = live.successor.as_ref().unwrap().clone();
        let predecessor_ready = live.ready.clone();
        let successor_ready = live.successor_ready.clone();
        let (_, clone_cost) = observe_allocations(|| candidate.clone());
        let (_, description_cost) = observe_allocations(|| {
            source_description(&candidate, successor_ready.as_ref().unwrap())
        });
        // A newer explicit display selection must not be overwritten. This
        // exercises the same real consumed cursor without the publish branch.
        snapshot.source_session = 0;
        let (promotion, without_publish) =
            observe_allocations(|| live.observe_cursor(cursor, snapshot, selected, description));
        assert_eq!(promotion.unwrap().1, cursor.identity.unwrap());
        assert_eq!(snapshot.source_session, 0);
        // Restore only the projection to compare the original consumed event's
        // publish branch. No provider, PCM, boundary permission or task changes.
        live.selection = predecessor;
        live.successor = Some(candidate);
        live.ready = predecessor_ready;
        live.successor_ready = successor_ready;
        snapshot.source_session = a.source_session;
        let (promotion, with_publish) =
            observe_allocations(|| live.observe_cursor(cursor, snapshot, selected, description));
        assert_eq!(promotion.unwrap().1, cursor.identity.unwrap());
        assert_eq!(snapshot.source_session, b);
        assert_eq!(selected.as_ref().unwrap().session, b);
        assert_eq!(snapshot.played_position_frames, 16);
        (without_publish, with_publish, clone_cost, description_cost)
    };
    h.player
        .queue_successor(None, h.library.database_generation(), 1)
        .unwrap();
    h.trace.consumption_ceiling.store(0, Ordering::Release);
    until(|| h.player.workers_finished().then_some(()));
    let final_snapshot = h.player.snapshot();
    assert_eq!(final_snapshot.state, DeviceState::Ended);
    assert_eq!(final_snapshot.source_session, b);
    assert_eq!(final_snapshot.played_position_frames, 3071);
    assert_eq!(final_snapshot.submitted_content_frames, 7164);
    assert_eq!(final_snapshot.starvation_frames, 0);
    let records = h.trace.sessions.lock().unwrap();
    assert_eq!(records.len(), 1);
    let record = records[0].lock().unwrap();
    assert!(record.closed && record.starts == 1);
    let expected: Vec<_> = [4093, 3071]
        .into_iter()
        .flat_map(|frames| (0..frames * 2).map(|i| sample(i) * 0.5))
        .collect();
    assert_eq!(&record.samples[..expected.len()], &expected);
    assert!(record.samples[expected.len()..].iter().all(|v| *v == 0.0));
    drop(record);
    drop(records);
    eprintln!(
        "PROMOTION_ALLOCATIONS no_publish={without_publish:?} publish={with_publish:?} one_selection_clone={clone_cost:?} description={description_cost:?}"
    );
    assert_eq!(
        clone_cost.0, 4,
        "Observer must see four owned source buffers"
    );
    assert_eq!(
        without_publish, description_cost,
        "An unrelated display needs no source copy"
    );
    assert_eq!(
        with_publish,
        (
            description_cost.0 + clone_cost.0,
            description_cost.1 + clone_cost.1
        ),
        "Publication needs exactly one independent Selection copy"
    );
}

#[test]
fn drain_only_admission_avoids_constructing_a_discarded_input() {
    let mut h = Harness::new(&[4093, 3071]);
    h.player.enable_continuous();
    h.trace.freeze_consumption.store(true, Ordering::Release);
    let a = h.admit(0, 0, DesiredState::Playing, 1);
    h.ready(a);
    let (b, ordinary) = observe_allocations(|| {
        h.player
            .queue_successor(Some(&h.sources[1]), h.library.database_generation(), 1)
            .unwrap()
            .unwrap()
    });
    let (_, clone_cost) = {
        let state = h.player.state.lock().unwrap();
        observe_allocations(|| {
            state
                .live
                .as_ref()
                .unwrap()
                .successor
                .as_ref()
                .unwrap()
                .clone()
        })
    };
    h.trace.freeze_consumption.store(false, Ordering::Release);
    until(|| (h.player.snapshot().source_session == b).then_some(()));
    h.player
        .queue_successor(None, h.library.database_generation(), 1)
        .unwrap();
    until(|| h.player.workers_finished().then_some(()));
    assert_eq!(h.player.snapshot().submitted_content_frames, 7164);
    h.trace.freeze_consumption.store(true, Ordering::Release);
    let a = h.admit(0, 0, DesiredState::Playing, 2);
    h.ready(a);
    let (queued, drain) = observe_allocations(|| {
        h.player
            .queue_successor_after_drain(&h.sources[1], h.library.database_generation(), 1)
            .unwrap()
            .unwrap()
    });
    h.trace.freeze_consumption.store(false, Ordering::Release);
    until(|| h.player.workers_finished().then_some(()));
    let snapshot = h.player.snapshot();
    assert_eq!(snapshot.state, DeviceState::Ended);
    assert_eq!(snapshot.source_session, a.source_session);
    assert_ne!(queued, a.source_session);
    assert_eq!(snapshot.played_position_frames, 4093);
    assert_eq!(snapshot.submitted_content_frames, 4093);
    let retired = h.retire(3);
    assert!(
        retired.reusable
            && retired.io_completed
            && retired.output_owner_joined
            && retired.output_stop_acknowledged
    );
    // An explicit next destination is re-admitted after the original drain.
    let next = h.admit(1, 31, DesiredState::Playing, 4);
    assert_ne!(next.source_session, queued);
    h.ready(next);
    h.player
        .queue_successor(None, h.library.database_generation(), 1)
        .unwrap();
    until(|| h.player.workers_finished().then_some(()));
    assert_eq!(h.player.snapshot().played_position_frames, 3071);
    let records = h.trace.sessions.lock().unwrap();
    assert_eq!(records.len(), 3);
    let drain_record = records[1].lock().unwrap();
    assert!(drain_record.closed && drain_record.starts == 1);
    let expected: Vec<_> = (0..4093 * 2).map(|i| sample(i) * 0.5).collect();
    assert_eq!(&drain_record.samples[..expected.len()], &expected);
    assert!(
        drain_record.samples[expected.len()..]
            .iter()
            .all(|v| *v == 0.0)
    );
    let next_record = records[2].lock().unwrap();
    assert_eq!(next_record.samples[0], sample(62) * 0.5);
    drop(next_record);
    drop(drain_record);
    drop(records);
    eprintln!(
        "DRAIN_ADMISSION_ALLOCATIONS ordinary={ordinary:?} drain={drain:?} discarded_input_clone={clone_cost:?}"
    );
    assert_eq!(clone_cost.0, 4);
    // The ordinary continuation additionally transfers one boxed Input; Finish
    // transfers none. The remaining difference must be one source-owner copy.
    assert_eq!(ordinary.0.checked_sub(drain.0), Some(clone_cost.0 + 1));
    assert_eq!(
        ordinary.1.checked_sub(drain.1),
        Some(clone_cost.1 + std::mem::size_of::<s::engine::Input>() as u64)
    );
}
