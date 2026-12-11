// GPL-3.0-only. Actual Application, coordinator, shared QueueDisplay and footer.
use super::*;
use slint::Model;

fn current_source_page(f: &mut Case) -> ApplicationSnapshot {
    let previous = f.snapshot().sources.page_request;
    let began = Instant::now();
    loop {
        f.turn();
        let snapshot = f.snapshot();
        if snapshot.sources.page_request > previous
            && !snapshot.sources.pending
            && snapshot.sources.page.as_ref().is_some_and(|page| {
                page.after_id == 0 && page.db_generation == snapshot.database_generation
            })
        {
            return snapshot;
        }
        assert_ne!(snapshot.state, ApplicationState::Error, "{snapshot:?}");
        assert!(
            began.elapsed() < Duration::from_secs(20),
            "Fresh current-generation source page did not arrive: {snapshot:?}"
        );
        // An automatic catalog request may own the one-slot mailbox. Retry
        // only this read request until an actual current page is published.
        if !snapshot.sources.pending {
            f.command(|| Command::ListSources { after: 0 });
        }
    }
}

fn remove_current_source(f: &mut Case) {
    let page = current_source_page(f);
    let before_generation = page.database_generation;
    assert!(page.sources.page.as_ref().unwrap().next_after_id.is_none());
    let id = page
        .sources
        .page
        .as_ref()
        .unwrap()
        .sources
        .iter()
        .find(|r| r.path.ends_with("generated-1.wav"))
        .unwrap()
        .id;
    f.command(|| Command::RequestSourceRemoval {
        id,
        page_request: page.sources.page_request,
    });
    let confirmation = f
        .wait(|s| {
            s.sources
                .confirmation
                .as_ref()
                .is_some_and(|c| c.id == id)
        })
        .sources
        .confirmation
        .unwrap();
    assert_eq!(confirmation.id, id);
    assert!(confirmation.path.ends_with("generated-1.wav"));
    let token = confirmation.token;
    assert_ne!(token, 0);
    f.command(|| Command::ConfirmSourceRemoval { token });
    let removed = f.wait(|s| {
        s.database_generation > before_generation
            && !s.sources.removing
            && !s.sources.pending
            && !s.queues.busy
            && s.playing.is_none()
            && s.sources.confirmation.is_none()
            && s.queues.rows.iter().any(|row| {
                Some(row.stamp.id) == s.queues.selected.map(CollectionId::Queue)
                    && row.stamp.library_revision == s.database_generation
            })
    });
    let began = Instant::now();
    while f.trace.active.load(Ordering::Acquire) != 0 {
        f.turn();
        assert!(
            began.elapsed() < Duration::from_secs(20),
            "Removed source output did not retire"
        );
    }
    let fresh = current_source_page(f);
    let sources = fresh.sources.page.as_ref().unwrap();
    assert!(fresh.database_generation >= removed.database_generation);
    assert_eq!(sources.db_generation, fresh.database_generation);
    assert!(
        sources.next_after_id.is_none(),
        "Fixture source page must be complete"
    );
    assert!(sources.sources.iter().all(|source| source.id != id));
    assert_eq!(
        sources.sources.len(),
        1,
        "The unrelated generated source survives"
    );
    assert!(sources.sources[0].path.ends_with("generated-2.wav"));
    eprintln!(
        "SOURCE_REMOVAL_COMMITTED id={} token={} before={} after={} fresh={}",
        id.get(), token, before_generation, removed.database_generation, sources.db_generation
    );
}

fn run_source_recovery(paused: bool, empty: bool) {
    let mut f = Case::new("source-recovery-root");
    let queue = f.create(if empty { &[1] } else { &[1, 2] });
    f.click_footer();
    f.playing(1);
    f.wait(|s| {
        !s.queues.busy
            && s.queues
                .current
                .is_some_and(|m| m.track == TrackId::new(1).unwrap())
            && s.playback
                .as_ref()
                .is_some_and(|p| p.played_position_frames >= 480)
    });
    if paused {
        f.command(|| Command::Pause);
        f.wait(|s| {
            !s.queues.busy
                && s.playback
                    .as_ref()
                    .is_some_and(|p| p.state == DeviceState::Paused)
        });
    }
    let opens_before_removal = f.trace.sessions.lock().unwrap().len();
    remove_current_source(&mut f);
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        f.turn();
        if !f.view().get_queue_loading()
            && f.view().get_queue_tracks().row_count() == usize::from(!empty)
            && f.view().get_dock_play_enabled() != empty
        {
            break;
        }
    }
    let s = f.snapshot();
    eprintln!(
        "Source recovery root: db={}, catalog={:?}, target={:?}, selected={:?}, rows={}, enabled={}, loading={}",
        s.database_generation,
        s.queues
            .rows
            .iter()
            .map(|r| (r.stamp.library_revision, r.count))
            .collect::<Vec<_>>(),
        s.queues.target,
        s.selected,
        f.view().get_queue_tracks().row_count(),
        f.view().get_dock_play_enabled(),
        f.view().get_queue_loading()
    );
    assert_eq!(s.queues.selected, Some(queue));
    assert_eq!(s.queues.target, None);
    assert_eq!(
        f.trace.sessions.lock().unwrap().len(),
        opens_before_removal,
        "Source recovery cannot automatically open another output"
    );
    assert!(
        s.playback
            .as_ref()
            .is_none_or(|p| !matches!(p.state, DeviceState::Playing | DeviceState::Draining))
    );
    assert_eq!(f.view().get_queue_tracks().row_count(), usize::from(!empty));
    assert_eq!(f.view().get_dock_play_enabled(), !empty);
    assert!(
        s.selected.is_none(),
        "A library highlight must not be needed for recovery"
    );
    if empty {
        f.library_selection(2);
        assert!(!f.view().get_dock_play_enabled());
    } else {
        let row = f.view().get_queue_tracks().row_data(0).unwrap();
        assert!(!row.title.is_empty());
        assert!(!row.current);
        assert!(row.relative_number.is_empty());
        f.click_footer();
        assert_eq!(f.playing(2).queues.selected, Some(queue));
    }
    f.close();
    eprintln!("SOURCE_RECOVERY_SUFFIX paused={paused} empty={empty} closed=true");
}

#[test]
fn source_recovery_root_playing_loss_displays_and_manually_plays_survivor() {
    run_source_recovery(false, false);
}
#[test]
fn source_recovery_root_paused_loss_displays_and_manually_plays_survivor() {
    run_source_recovery(true, false);
}
#[test]
fn source_recovery_root_zero_survivors_remains_disabled_despite_library_highlight() {
    run_source_recovery(false, true);
}
