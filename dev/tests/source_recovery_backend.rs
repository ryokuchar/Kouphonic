// GPL-3.0-only. Exact source-loss count publication windows on the real owner.
use super::*;

fn loss_at_count(h: &mut Harness) -> QueueId {
    let a = h.create("Recovery", Some(1));
    h.queue(QueueCommand::Append {
        stamp: h.stamp(a),
        track: TrackId::new(2).unwrap(),
    });
    h.queue(QueueCommand::Select(a));
    h.send(Command::Play);
    h.settle();
    // The normal owner may already have an admitted source Catalog request.
    // Retire that original reply before admitting this fixture's legacy List.
    until(|| {
        if let Some(reply) = h.owner.library.poll_source_result() { h.owner.source_result(reply); }
        h.owner.maintenance.is_none().then_some(())
    });
    h.owner.list_sources(0);
    assert!(matches!(h.owner.maintenance, Some(PendingMaintenance::List { .. })));
    until(|| {
        let r = h.owner.library.poll_source_result()?;
        assert!(matches!(&r.result, Ok(crate::worker::SourceResponse::Page(_))));
        h.owner.source_result(r);
        Some(())
    });
    let id = h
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
        .id;
    h.owner
        .request_source_removal(id, h.owner.view.sources.page_request);
    let token = h.owner.view.sources.confirmation.as_ref().unwrap().token;
    h.owner.confirm_source_removal(token);
    let reply = until(|| h.owner.library.poll_source_result());
    h.owner.view.database_generation = h.owner.library.database_generation();
    h.owner.queue_library_changed();
    h.owner.refresh_page();
    h.owner.source_result(reply);
    until(|| {
        h.owner.poll_retirement();
        h.tick();
        (h.owner
            .queues
            .waiting
            .is_some_and(|(_, p)| p == Phase::CatalogScan)
            && h.owner.retiring.is_none())
        .then_some(())
    });
    a
}

#[test]
fn source_recovery_backend_stale_count_is_discarded_and_coalesced_once() {
    let mut h = Harness::new();
    let a = loss_at_count(&mut h);
    let reply = until(|| h.owner.library.poll_collection());
    assert!(
        matches!(reply.result().unwrap(),S::ScanProgress{progress,..} if progress.complete && progress.count==1)
    );
    let old = h.owner.library.database_generation();
    let path = h._root.paths.root().join("new-library-member.wav");
    wave(&path, 48000);
    let id = h.owner.library.try_import(&path).unwrap();
    until(|| {
        while h.owner.library.try_result().is_some() {}
        let p = h.owner.library.import_progress();
        (p.request_id == id && p.finished() && p.completion_fence).then_some(())
    });
    assert!(h.owner.library.database_generation() > old);
    h.owner.queue_library_changed();
    assert!(h.owner.queue_consume_collection_reply(&reply));
    drop(reply);
    assert!(h.owner.view.queues.rows.iter().all(|r| r.count.is_none()));
    h.settle();
    let row = h
        .owner
        .view
        .queues
        .rows
        .iter()
        .find(|r| r.stamp.id == CollectionId::Queue(a))
        .unwrap();
    assert_eq!(
        row.stamp.library_revision,
        h.owner.library.database_generation()
    );
    assert_eq!(row.count, Some(1));
    assert_eq!(h.owner.view.queues.target, None);
    assert_eq!(h.owner.view.playing, None);
    assert!(!h.owner.queues.halted);
    h.close();
}

#[test]
fn source_recovery_backend_count_never_overwrites_later_pause_stop_or_play() {
    for control in 0..3 {
        let mut h = Harness::new();
        let a = loss_at_count(&mut h);
        h.send(match control {
            0 => Command::Pause,
            1 => Command::Stop,
            _ => Command::Play,
        });
        let latest = h.owner.action;
        h.settle();
        assert_eq!(h.owner.action, latest);
        assert_eq!(h.owner.view.queues.selected, Some(a));
        assert_eq!(
            h.owner
                .view
                .queues
                .rows
                .iter()
                .find(|r| r.stamp.id == CollectionId::Queue(a))
                .unwrap()
                .count,
            Some(1)
        );
        if control == 2 {
            assert_eq!(h.owner.view.queues.target, Some(TrackId::new(2).unwrap()));
            assert_eq!(h.state().state, DeviceState::Playing);
        } else {
            assert_eq!(h.owner.view.playing, None);
            assert_eq!(h.owner.view.queues.target, None);
        }
        h.close();
    }
}
