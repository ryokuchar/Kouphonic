// GPL-3.0-only. Actual source confirmation/SQL reply/Queue verification owners.
use super::*;

fn live_pair(overlap: bool, third: bool) -> Harness {
    live_pair_mode(overlap, third, false)
}
pub(super) fn live_pair_mode(overlap: bool, third: bool, boundary: bool) -> Harness {
    let mut h = Harness::with_passthrough();
    if boundary {
        h.owner.enable_queue_boundary_runtime();
    }
    if overlap {
        let folder = h._root.paths.root().to_path_buf();
        let request = h
            .owner
            .library
            .try_import_source(crate::worker::SourceKind::Folder, &folder)
            .unwrap();
        until(|| {
            while h.owner.library.try_result().is_some() {}
            let p = h.owner.library.import_progress();
            (p.request_id == request && p.finished() && p.retired).then_some(())
        });
        h.owner.view.database_generation = h.owner.library.database_generation();
        h.owner.queue_library_changed();
        h.settle();
    }
    let id = h.create("Source disposition", Some(1));
    for track in if third { vec![2, 3] } else { vec![2] } {
        h.queue(QueueCommand::Append {
            stamp: h.stamp(id),
            track: TrackId::new(track).unwrap(),
        });
    }
    h.queue(QueueCommand::Select(id));
    h.send(Command::Play);
    h.settle();
    until(|| {
        h.tick();
        h.owner
            .successor_projection
            .as_ref()
            .filter(|p| p.source.anchor.id() == TrackId::new(2).unwrap())
            .map(|_| ())
    });
    h.settle();
    h
}
pub(super) fn settle_source_maintenance(h: &mut Harness) {
    until(|| {
        if let Some(reply) = h.owner.library.poll_source_result() {
            h.owner.source_result(reply);
        }
        h.owner.maintenance.is_none().then_some(())
    });
}
pub(super) fn request(h: &mut Harness, number: i64) -> crate::worker::SourceResult {
    settle_source_maintenance(h);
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
        .find(|r| r.path.ends_with(&format!("generated-{number}.wav")))
        .unwrap()
        .id;
    h.owner
        .request_source_removal(id, h.owner.view.sources.page_request);
    let token = h.owner.view.sources.confirmation.as_ref().unwrap().token;
    let epoch = h.owner.epoch;
    let action = h.owner.shared.latest_action.load(Ordering::Acquire);
    h.app
        .admit_command(Command::ConfirmSourceRemoval { token }, true)
        .unwrap();
    h.drain_commands();
    assert_eq!(
        h.owner.epoch, epoch,
        "accepted source maintenance does not retire future audio work"
    );
    assert_eq!(h.owner.shared.latest_action.load(Ordering::Acquire), action);
    until(|| h.owner.library.poll_source_result())
}
fn register(
    h: &mut Harness,
) -> (
    Arc<crate::playback::typed_transport::boundary::Session>,
    crate::worker::playback_authority::BoundaryRegistrationReceipt,
) {
    let selected = h.sql(R::State, |r| match r {
        S::State(s) => *s,
        _ => panic!(),
    });
    let candidate = h.owner.successor_projection.take().unwrap();
    let bundle = h
        .owner
        .queue_boundary_registration(selected, Some(&candidate.source))
        .unwrap();
    h.owner.successor_projection = Some(candidate);
    let (admission, receiver) = h
        .owner
        .playback
        .as_ref()
        .unwrap()
        .register_boundary_proof(
            bundle.generation,
            bundle.identity,
            bundle.expected,
            bundle.track,
            bundle.facts,
            bundle.proof,
        )
        .unwrap();
    assert_eq!(admission.notification_error, None);
    let receipt = until(|| receiver.try_recv().ok()).unwrap();
    bundle
        .session
        .gate
        .authorize(bundle.expected.authorization())
        .unwrap();
    (bundle.session, receipt)
}
#[test]
fn source_owner_unrelated_and_overlapping_removal_preserve_actual_a_b_projection_and_epoch() {
    for overlap in [false, true] {
        let mut h = live_pair(overlap, false);
        let before = h.state();
        let epoch = h.owner.epoch;
        let b = h.owner.successor_projection.as_ref().unwrap().session;
        let pointer = Arc::as_ptr(
            &h.owner
                .successor_projection
                .as_ref()
                .unwrap()
                .source
                .technical,
        );
        let (session, registered) = register(&mut h);
        let original = session.gate.snapshot();
        let result = request(&mut h, if overlap { 1 } else { 3 });
        if overlap {
            assert!(
                session.gate.try_commit(original.authorization()).is_err(),
                "the adopted conservative raw-membership hook may revoke overlap for exact reproof"
            );
            let crate::worker::SourceResponse::Removed(removal) = result.result.as_ref().unwrap()
            else {
                panic!()
            };
            assert!(removal.watched_track_available);
        } else {
            assert_eq!(
                session.gate.snapshot(),
                original,
                "unrelated raw membership keeps the original gate"
            );
        }
        h.owner.source_result(result);
        h.settle();
        let after = h.state();
        assert_eq!(
            (after.generation, after.source_session),
            (before.generation, before.source_session)
        );
        assert_eq!(h.owner.epoch, epoch);
        let projection = h.owner.successor_projection.as_ref().unwrap();
        assert_eq!(projection.session, b);
        assert_eq!(Arc::as_ptr(&projection.source.technical), pointer);
        assert_eq!(
            h.owner
                .playback
                .as_ref()
                .unwrap()
                .successor_receipt()
                .unwrap()
                .source_session,
            Some(b)
        );
        assert!(
            h.owner
                .library
                .playback_authority()
                .retire_owned_boundary(&session, registered.token)
        );
        h.close();
    }
}
#[test]
fn source_owner_selected_third_loss_fences_original_registration_but_preserves_valid_a_b() {
    let mut h = live_pair(false, true);
    let before = h.state();
    let epoch = h.owner.epoch;
    let b = h.owner.successor_projection.as_ref().unwrap().session;
    let (session, registered) = register(&mut h);
    let old = session.gate.snapshot();
    let result = request(&mut h, 3);
    assert_ne!(session.gate.snapshot(), old);
    assert!(session.gate.try_commit(old.authorization()).is_err());
    h.owner.source_result(result);
    h.settle();
    assert_eq!(h.state().generation, before.generation);
    assert_eq!(h.owner.epoch, epoch);
    assert_eq!(h.owner.successor_projection.as_ref().unwrap().session, b);
    assert!(
        h.owner
            .library
            .playback_authority()
            .retire_owned_boundary(&session, registered.token)
    );
    h.close();
}
#[test]
fn source_owner_current_final_source_loss_joins_and_stops_without_choosing_next_member() {
    let mut h = live_pair(false, false);
    let before = h.state();
    let result = request(&mut h, 1);
    h.owner.source_result(result);
    h.settle();
    until(|| {
        h.tick();
        h.owner.view.playing.is_none().then_some(())
    });
    assert_ne!(h.state().state, DeviceState::Playing);
    assert!(h.owner.view.queues.current.is_none() && h.owner.view.queues.target.is_none());
    assert_eq!(h.owner.playback_intent, PlaybackIntent::Paused);
    let retired = h.owner.view.queues.last_retirement.unwrap();
    assert_eq!(retired.retired_generation, before.generation);
    assert!(retired.reusable && retired.io_completed && retired.output_owner_joined);
    h.close();
}
#[test]
fn source_owner_late_watched_a_reply_cannot_close_actually_consumed_b() {
    let mut h = live_pair(false, false);
    let before = h.state();
    let result = request(&mut h, 3);
    // Mirror the original Owner::run generation observer while retaining this
    // original source reply to discriminate the watched-A/consumed-B race.
    h.owner.view.database_generation = h.owner.library.database_generation();
    h.owner.queue_library_changed();
    until(|| {
        h.simulation.credit.store(128, Ordering::Release);
        h.tick();
        (h.owner.view.playing == Some(TrackId::new(2).unwrap())).then_some(())
    });
    let consumed = h.state();
    assert_ne!(consumed.source_session, before.source_session);
    let epoch = h.owner.epoch;
    h.owner.source_result(result);
    h.settle();
    assert_eq!(h.state().generation, before.generation);
    assert_eq!(h.state().source_session, consumed.source_session);
    assert_eq!(h.owner.epoch, epoch);
    assert_eq!(
        h.owner.selected_source.as_ref().unwrap().0.anchor.id(),
        TrackId::new(2).unwrap()
    );
    h.close();
}
