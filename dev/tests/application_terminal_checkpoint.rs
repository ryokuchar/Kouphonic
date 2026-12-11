// GPL-3.0-only. Focused original-SQL terminal-probe proof/cancellation controls.
use super::*;

fn destination(h: &mut Harness) {
    let original = until(|| {
        h.tick();
        h.owner.queues.waiting.filter(|(_, phase)| {
            *phase == Phase::Destination
                && h.owner
                    .queues
                    .job
                    .as_ref()
                    .is_some_and(|j| j.terminal_probe)
        })
    });
    let reply = until(|| h.owner.library.poll_collection());
    assert_eq!(reply.request_id(), original.0);
    assert!(reply.result().is_ok());
    assert!(h.owner.queue_consume_collection_reply(&reply));
    drop(reply);
}
fn next_reply(h: &mut Harness) -> (Phase, w::Reply) {
    let original = until(|| {
        h.tick();
        h.owner.queues.waiting
    });
    let reply = until(|| h.owner.library.poll_collection());
    assert_eq!(reply.request_id(), original.0);
    (original.1, reply)
}
fn cursor(h: &mut Harness) -> String {
    let stamp = h.owner.queues.active.unwrap();
    h.sql(R::Cursor(stamp), |r| match r {
        S::Cursor(value) => format!("{value:?}"),
        _ => panic!("original cursor read expected"),
    })
}
fn invalid_cursor(reply: &w::Reply) -> bool {
    match reply.result() {
        Err(crate::worker::LibraryError::Io(e)) => {
            e.get_ref()
                .and_then(|e| e.downcast_ref::<crate::collections::CollectionError>())
                == Some(&crate::collections::CollectionError::InvalidCursor)
        }
        _ => false,
    }
}
#[test]
fn collapse_initial_probe_removes_only_discarded_ordinal_rpc() {
    let mut h = pair(true);
    terminal_before_owner(&mut h);
    destination(&mut h);
    let mut ordinals = 0;
    let mut ids = Vec::new();
    loop {
        let (phase, reply) = next_reply(&mut h);
        ids.push((reply.request_id(), format!("{phase:?}")));
        assert!(reply.result().is_ok());
        if phase == Phase::ValidateCursor {
            ordinals += 1;
        }
        assert!(h.owner.queue_consume_collection_reply(&reply));
        drop(reply);
        if phase == Phase::Checkpoint {
            break;
        }
    }
    eprintln!("COLLAPSE_QUERY original_initial_rpcs={ids:?} ordinal_count={ordinals}");
    until(|| {
        h.simulation.credit.store(128, Ordering::Release);
        let s = present(&mut h);
        assert!(s.transport_stoppable);
        (s.playing == Some(TrackId::new(3).unwrap())
            && s.playback.as_ref().unwrap().played_position_frames > 0)
            .then_some(())
    });
    assert_eq!(h.simulation.output_audit().2, 2);
    h.close();
    assert_eq!(
        ordinals, 0,
        "the complete transactional Checkpoint subsumes the discarded initial ordinal"
    );
    assert_eq!(
        ids.len(),
        1,
        "retain the full first Checkpoint, remove exactly one weaker RPC"
    );
}
#[test]
fn collapse_changed_observation_first_checkpoint_is_lost_current_not_halted() {
    let mut h = pair(true);
    terminal_before_owner(&mut h);
    destination(&mut h);
    let before = cursor(&mut h);
    // A valid-shaped stale source witness, authenticated by the real store.
    h.owner
        .queues
        .job
        .as_mut()
        .unwrap()
        .old
        .as_mut()
        .unwrap()
        .file_bytes += 1;
    let failure = loop {
        let (phase, reply) = next_reply(&mut h);
        if phase == Phase::Checkpoint {
            break reply;
        }
        assert_eq!(phase, Phase::ValidateCursor);
        assert!(reply.result().is_ok());
        assert!(h.owner.queue_consume_collection_reply(&reply));
        drop(reply);
    };
    assert!(
        invalid_cursor(&failure),
        "actual transactional source-fact rejection required"
    );
    assert!(h.owner.queue_consume_collection_reply(&failure));
    drop(failure);
    let halted = h.owner.queues.halted;
    let no_source = h.owner.selected_source.is_none();
    let intent = h.owner.playback_intent;
    assert_eq!(
        cursor(&mut h),
        before,
        "failed Checkpoint must preserve the durable old cursor"
    );
    assert_eq!(h.simulation.output_audit().2, 1);
    h.close();
    assert!(
        !halted,
        "current source loss is not whole Queue authority termination"
    );
    assert!(no_source);
    assert_eq!(intent, PlaybackIntent::Paused);
}
#[test]
fn collapse_missing_source_membership_at_first_proof_preserves_safe_loss() {
    let mut h = pair(true);
    terminal_before_owner(&mut h);
    super::super::source_disposition::settle_source_maintenance(&mut h);
    h.owner.list_sources(0);
    let page = until(|| h.owner.library.poll_source_result());
    h.owner.source_result(page);
    let id = h
        .owner
        .view
        .sources
        .page
        .as_ref()
        .unwrap()
        .sources
        .iter()
        .find(|s| s.path.ends_with("short-source"))
        .unwrap()
        .id;
    h.owner
        .request_source_removal(id, h.owner.view.sources.page_request);
    let token = h.owner.view.sources.confirmation.as_ref().unwrap().token;
    h.app
        .admit_command(Command::ConfirmSourceRemoval { token }, true)
        .unwrap();
    h.drain_commands();
    let removed = until(|| h.owner.library.poll_source_result());
    // The real committed source-removal result stays owned. The independent
    // ordinary SQL lane must reject the now-missing current member itself.
    destination(&mut h);
    let before = cursor(&mut h);
    let (phase, reply) = next_reply(&mut h);
    let expected_loss = if phase == Phase::ValidateCursor {
        matches!(reply.result(), Ok(S::OptionalNumber(None)))
    } else {
        phase == Phase::Checkpoint && invalid_cursor(&reply)
    };
    assert!(
        expected_loss,
        "phase={phase:?}, result={:?}",
        reply.result()
    );
    eprintln!(
        "COLLAPSE_MEMBERSHIP phase={phase:?}, actual_reply={:?}",
        reply.result()
    );
    assert!(h.owner.queue_consume_collection_reply(&reply));
    drop(reply);
    let halted = h.owner.queues.halted;
    let lost = h.owner.selected_source.is_none();
    assert_eq!(cursor(&mut h), before);
    h.owner.source_result(removed);
    h.settle();
    assert_eq!(h.simulation.output_audit().2, 1);
    h.close();
    assert!(!halted);
    assert!(lost);
}
#[test]
fn collapse_late_first_checkpoint_cannot_defeat_controls() {
    for control in 0..4 {
        let mut h = pair(true);
        terminal_before_owner(&mut h);
        destination(&mut h);
        let reply = loop {
            let (phase, reply) = next_reply(&mut h);
            assert!(reply.result().is_ok());
            if phase == Phase::Checkpoint {
                break reply;
            }
            assert_eq!(phase, Phase::ValidateCursor);
            assert!(h.owner.queue_consume_collection_reply(&reply));
            drop(reply);
        };
        match control {
            0 => {
                h.app.try_play_pause(true, h.owner.epoch, None).unwrap();
                h.drain_commands();
            }
            1 => h.send(Command::Stop),
            2 => h.app.request_close(),
            _ => {
                let id = h.owner.view.queues.selected.unwrap();
                h.send(Command::Queue(QueueCommand::PlayMember {
                    stamp: h.stamp(id),
                    member: CollectionMember {
                        track: TrackId::new(1).unwrap(),
                        ordinal: 0,
                    },
                }));
            }
        }
        assert!(h.owner.queue_consume_collection_reply(&reply));
        drop(reply);
        if control == 3 {
            until(|| {
                let s = present(&mut h);
                (s.playing == Some(TrackId::new(1).unwrap())
                    && s.playback.as_ref().unwrap().state == DeviceState::Playing)
                    .then_some(())
            });
            for _ in 0..25 {
                assert_eq!(present(&mut h).playing, Some(TrackId::new(1).unwrap()));
            }
            assert_eq!(h.simulation.output_audit().2, 2);
        } else if control != 2 {
            for _ in 0..60 {
                let s = present(&mut h);
                assert!(!s.transport_stoppable);
                thread::sleep(Duration::from_millis(1));
            }
            assert_eq!(h.simulation.output_audit().2, 1);
        }
        let simulation = h.simulation.clone();
        h.close();
        assert_eq!(
            simulation.output_audit().2,
            if control == 3 { 2 } else { 1 }
        );
    }
}
