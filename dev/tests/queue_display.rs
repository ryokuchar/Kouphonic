//! Real sole-router requests with generated SQL roots. No native window/audio.
use super::*;
use kouphonic::{
    application::{Application, ApplicationState, CollectionClient},
    collections::CollectionName,
    query::TrackId,
};
use std::time::{Duration, Instant};
fn track(id: i64) -> TrackId {
    TrackId::new(id).unwrap()
}
fn ready(app: &Application) {
    let start = Instant::now();
    while !app
        .snapshot()
        .is_some_and(|s| s.state == ApplicationState::Ready)
    {
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "Startup did not become ready: {:?}",
            app.snapshot()
                .map(|s| (s.state, s.error, s.library_failure))
        );
        std::thread::yield_now();
    }
}
fn request(app: &Application, id: u64, mut request: Request) -> Payload {
    let start = Instant::now();
    loop {
        match app.try_collection_request(CollectionClient::QueueDisplay, id, request) {
            Ok(()) => break,
            Err((
                kouphonic::application::CommandAdmission::Busy
                | kouphonic::application::CommandAdmission::Full,
                retained,
            )) => request = *retained,
            Err(error) => panic!("Unexpected request refusal: {error:?}"),
        }
        assert!(start.elapsed() < Duration::from_secs(15));
        std::thread::yield_now();
    }
    loop {
        if let Some(c) = app.take_collection_completion() {
            assert_eq!(c.local_ticket, id);
            assert!(c.admission.is_none());
            return c.result.unwrap();
        }
        assert!(start.elapsed() < Duration::from_secs(15));
        std::thread::yield_now();
    }
}
fn drain(app: &Application, display: &QueueDisplay) {
    let start = Instant::now();
    while display.busy() {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "{:?}",
            display.error()
        );
        if let Some((id, r)) = display.next() {
            display.accept(id, request(app, id, r)).unwrap();
        } else {
            std::thread::yield_now();
        }
    }
    assert!(display.error().is_none());
}
fn close(app: Application) {
    app.request_close();
    let start = Instant::now();
    while !app.is_finished() {
        assert!(start.elapsed() < Duration::from_secs(20));
        std::thread::yield_now();
    }
    app.join().unwrap();
}
#[test]
fn real_router_titles_dense_gaps_late_viewport_and_consumed_current_change() {
    let sb = crate::test_support::Sandbox::new("queue-display-ranks");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 400).unwrap();
    let mut stamp = db
        .create_playlist(CollectionName::new("Display").unwrap())
        .unwrap();
    for id in 1..=390 {
        stamp = db.append_member(stamp, track(id)).unwrap();
    }
    for id in [2, 3, 129, 260] {
        stamp = db.remove_member(stamp, track(id)).unwrap();
    }
    db.close().unwrap();
    let app = Application::start_at(sb.paths.clone()).unwrap();
    ready(&app);
    let budget = app.collection_page_budget();
    // A retained destination/catalog page coexists with two queue pages and
    // the assembly/incoming pair without exceeding the shared four slots.
    let catalog_lease = budget.reserve().unwrap();
    let display = QueueDisplay::new(budget.clone());
    display.bind(
        Some(stamp),
        Some(CollectionMember {
            track: track(261),
            ordinal: 260,
        }),
    );
    display.viewport([128, 256]);
    drain(&app, &display);
    assert_eq!(display.row_count(), 386);
    assert_eq!(display.take_number_labels().unwrap().len(), 256);
    assert!(display.take_number_labels().is_none());
    assert_eq!(
        display.capture_member(display.row_data(255).unwrap().token.as_str()),
        Some((
            stamp,
            CollectionMember {
                track: track(259),
                ordinal: 258
            }
        ))
    );
    assert_eq!(
        display.row_data(255).unwrap().relative_number.as_str(),
        "-1"
    );
    assert_eq!(display.row_data(256).unwrap().relative_number.as_str(), "0");
    assert!(display.row_data(256).unwrap().current);
    assert!(display.row_data(256).unwrap().title.starts_with('曲'));
    assert_eq!(budget.metrics().used_slots, 3);
    assert!(budget.metrics().high_used_slots <= 4);
    let retained: Vec<_> = display
        .state
        .borrow()
        .pages
        .iter()
        .map(|p| (p.page.clone(), p.rows[0].title.as_str().as_ptr()))
        .collect();
    display.bind(
        Some(stamp),
        Some(CollectionMember {
            track: track(259),
            ordinal: 258,
        }),
    );
    assert_eq!(display.row_count(), 386);
    assert!(display.next().is_none(), "Known dense rank needs no SQL");
    drain(&app, &display);
    assert_eq!(display.row_data(256).unwrap().relative_number.as_str(), "1");
    assert_eq!(display.take_number_labels().unwrap().len(), 256);
    for (page, (old, title)) in display.state.borrow().pages.iter().zip(&retained) {
        assert!(Arc::ptr_eq(&page.page, old));
        assert_eq!(page.rows[0].title.as_str().as_ptr(), *title);
    }
    // A current outside both retained pages uses only a bounded rank scan.
    display.bind(
        Some(stamp),
        Some(CollectionMember {
            track: track(1),
            ordinal: 0,
        }),
    );
    assert_eq!(display.row_count(), 386);
    assert!(display.has_current(), "The exact prior display survives a pending dense-rank lookup");
    assert_eq!(display.take_number_labels().unwrap().len(), 256);
    let mut rank_requests = 0;
    while let Some((id, r)) = display.next() {
        assert!(matches!(r, Request::BeginRank { .. } | Request::Scan(_)));
        rank_requests += 1;
        display.accept(id, request(&app, id, r)).unwrap();
        if rank_requests == 1 {
            assert!(display.take_number_labels().is_none());
        }
    }
    assert_eq!(rank_requests, 2);
    assert_eq!(display.take_number_labels().unwrap().len(), 256);
    assert!(display.take_number_labels().is_none());
    assert_eq!(
        display.row_data(256).unwrap().relative_number.as_str(),
        "256"
    );
    for (page, (old, title)) in display.state.borrow().pages.iter().zip(&retained) {
        assert!(Arc::ptr_eq(&page.page, old));
        assert_eq!(page.rows[0].title.as_str().as_ptr(), *title);
    }
    drop(retained);
    // Off-page follow shares this same bounded demand owner. Manual activity
    // restores viewport precedence; a late page cannot restore the old reveal.
    let follow = display.current_target().unwrap();
    assert!(display.demand_follow(follow));
    assert!(!display.follow_ready(follow));
    let (late, query) = display.next().unwrap();
    let reply = request(&app, late, query);
    display.cancel_follow();
    display.accept(late, reply).unwrap();
    assert!(!display.follow_ready(follow));
    assert!(display.demand_follow(follow));
    drain(&app, &display);
    assert!(display.follow_ready(follow));
    display.viewport([256, 384]);
    assert!(
        display.follow_ready(follow),
        "Active exact reveal has demand precedence"
    );
    display.cancel_follow();
    assert!(!display.follow_ready(follow));
    assert!(budget.metrics().high_used_slots <= 4);
    display.bind(Some(stamp), None);
    drain(&app, &display);
    assert!(!display.has_current());
    assert!(display.row_data(256).unwrap().relative_number.is_empty());
    assert!(!display.row_data(256).unwrap().current);
    display.viewport([0, 128]);
    drain(&app, &display);
    assert_eq!(
        display.capture_member(display.row_data(0).unwrap().token.as_str()),
        Some((
            stamp,
            CollectionMember {
                track: track(1),
                ordinal: 0
            }
        ))
    );
    display.bind(None, None);
    drop(catalog_lease);
    assert_eq!(budget.metrics().used_slots, 0);
    close(app);
}

#[test]
fn empty_physical_chunks_are_progress_and_unavailable_current_hides_numbers() {
    let sb = crate::test_support::Sandbox::new("queue-display-empty-chunks");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 390).unwrap();
    let mut stamp = db
        .create_playlist(CollectionName::new("Missing chunks").unwrap())
        .unwrap();
    for id in 1..=390 {
        stamp = db.append_member(stamp, track(id)).unwrap();
    }
    for id in 6..=300 {
        db.hide_track_for_test(track(id));
    }
    stamp = db.collection_summary(stamp.id).unwrap().stamp;
    // The existing hide fixture does not maintain cached collection counts.
    // Finish the normal bounded count protocol before reopening strict schema.
    let mut count = db.begin_membership_count(stamp).unwrap();
    while !db.step_membership_scan(&mut count).unwrap().complete {}
    db.close().unwrap();
    let app = Application::start_at(sb.paths.clone()).unwrap();
    ready(&app);
    let display = QueueDisplay::new(app.collection_page_budget());
    display.bind(
        Some(stamp),
        Some(CollectionMember {
            track: track(350),
            ordinal: 349,
        }),
    );
    let mut empty = 0;
    let start = Instant::now();
    while display.busy() {
        assert!(start.elapsed() < Duration::from_secs(20));
        if let Some((id, r)) = display.next() {
            let payload = request(&app, id, r);
            if matches!(&payload, Payload::RichMembers { page, next_after: Some(_), .. } if page.rows().is_empty())
            {
                empty += 1;
            }
            display.accept(id, payload).unwrap();
        }
    }
    assert!(empty > 0);
    assert_eq!(display.row_count(), 95);
    assert_eq!(display.row_data(4).unwrap().relative_number.as_str(), "-50");
    assert!(display.row_data(54).unwrap().current);
    display.bind(
        Some(stamp),
        Some(CollectionMember {
            track: track(100),
            ordinal: 99,
        }),
    );
    assert_eq!(display.row_count(), 95);
    let (id, r) = display.next().unwrap();
    assert!(matches!(r, Request::BeginRank { .. }));
    display.accept(id, request(&app, id, r)).unwrap();
    assert!(display.next().is_none());
    assert!(!display.has_current());
    assert!(display.row_data(4).unwrap().relative_number.is_empty());
    display.bind(None, None);
    close(app);
}

#[test]
fn rejected_queue_page_keeps_prior_rows_and_admission_owner() {
    let budget = PageBudget::new();
    let display = QueueDisplay::new(budget.clone());
    let stamp = CollectionStamp {
        id: kouphonic::collections::CollectionId::Playlist(
            kouphonic::collections::PlaylistId::new(1).unwrap(),
        ),
        generation: kouphonic::collections::MembershipGeneration::new(1).unwrap(),
        revision: 0,
        library_revision: 0,
    };
    display.bind(Some(stamp), None);
    let mut builder = budget.reserve().unwrap();
    builder
        .push_projection(track(1), "Original", "", "")
        .unwrap();
    charge_projection(&mut builder, 1).unwrap();
    let page = builder.finish_at(PageStamp::default(), 0);
    let positions = vec![0];
    let rows = project_rows(&page, &positions, None, None, 1).unwrap();
    {
        let mut s = display.state.borrow_mut();
        s.count = Some(1);
        s.page_serial = 1;
        s.pages.push(PresentedPage {
            rows,
            page,
            positions,
            stamp,
        });
        s.phase = Phase::Load {
            target: 0,
            after: None,
        };
    }
    let (id, _) = display.next().unwrap();
    let mut incoming = budget.reserve().unwrap();
    incoming
        .push_projection(track(1), "bad\0title", "", "")
        .unwrap();
    assert!(
        display
            .accept(
                id,
                Payload::RichMembers {
                    stamp,
                    page: incoming.finish_at(PageStamp::default(), 0),
                    positions: vec![0],
                    next_after: None,
                    inspected: 1
                }
            )
            .is_err()
    );
    assert_eq!(display.row_data(0).unwrap().title.as_str(), "Original");
    assert_eq!(budget.metrics().used_slots, 1);
    display.bind(None, None);
    assert_eq!(budget.metrics().used_slots, 0);
}
#[test]
fn old_current_rank_and_old_rich_reply_are_drained_without_publication() {
    let sb = crate::test_support::Sandbox::new("queue-display-stale");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 3).unwrap();
    let mut stamp = db
        .create_playlist(CollectionName::new("Stale").unwrap())
        .unwrap();
    for id in 1..=3 {
        stamp = db.append_member(stamp, track(id)).unwrap();
    }
    db.close().unwrap();
    let app = Application::start_at(sb.paths.clone()).unwrap();
    ready(&app);
    let display = QueueDisplay::new(app.collection_page_budget());
    display.bind(
        Some(stamp),
        Some(CollectionMember {
            track: track(1),
            ordinal: 0,
        }),
    );
    loop {
        let (id, r) = display.next().unwrap();
        let rank = matches!(r, Request::Scan(t) if t.rank_track().is_some());
        let response = request(&app, id, r);
        if rank {
            display.bind(
                Some(stamp),
                Some(CollectionMember {
                    track: track(3),
                    ordinal: 2,
                }),
            );
            display.accept(id, response).unwrap();
            break;
        }
        display.accept(id, response).unwrap();
    }
    assert!(!display.has_current());
    assert_eq!(display.row_count(), 3);
    loop {
        let (id, r) = display.next().unwrap();
        let rich = matches!(r, Request::RichMembers { .. });
        let response = request(&app, id, r);
        if rich {
            display.bind(None, None);
            display.accept(id, response).unwrap();
            break;
        }
        display.accept(id, response).unwrap();
    }
    assert_eq!(display.row_count(), 0);
    assert!(!display.has_current());
    assert_eq!(app.collection_page_budget().metrics().used_slots, 0);
    close(app);
}
#[test]
fn shared_budget_waits_before_rich_request_and_releases_assembly_on_invalidation() {
    let budget = PageBudget::new();
    let display = QueueDisplay::new(budget.clone());
    let stamp = CollectionStamp {
        id: kouphonic::collections::CollectionId::Playlist(
            kouphonic::collections::PlaylistId::new(1).unwrap(),
        ),
        generation: kouphonic::collections::MembershipGeneration::new(1).unwrap(),
        revision: 0,
        library_revision: 0,
    };
    display.bind(Some(stamp), None);
    {
        let mut s = display.state.borrow_mut();
        s.count = Some(1);
        s.phase = Phase::Idle;
    }
    let held: Vec<_> = (0..4).map(|_| budget.reserve().unwrap()).collect();
    assert!(display.next().is_none());
    assert!(display.state.borrow().pending.is_none());
    drop(held);
    assert!(matches!(
        display.next().unwrap().1,
        Request::RichMembers { .. }
    ));
    assert_eq!(budget.metrics().used_slots, 1);
    display.bind(None, None);
    assert_eq!(budget.metrics().used_slots, 0);
}

fn cached_display(budget: &PageBudget) -> (QueueDisplay, CollectionStamp) {
    let stamp = CollectionStamp {
        id: kouphonic::collections::CollectionId::Playlist(
            kouphonic::collections::PlaylistId::new(1).unwrap(),
        ),
        generation: kouphonic::collections::MembershipGeneration::new(1).unwrap(),
        revision: 0,
        library_revision: 0,
    };
    let display = QueueDisplay::new(budget.clone());
    display.bind(Some(stamp), None);
    let mut builder = budget.reserve().unwrap();
    for id in 1..=128 {
        builder
            .push_projection(track(id), &format!("Title {id}"), "", "")
            .unwrap();
    }
    charge_projection(&mut builder, 128).unwrap();
    let page = builder.finish_at(PageStamp::default(), 0);
    let positions = (0..128).collect::<Vec<_>>();
    let rows = project_rows(&page, &positions, None, None, 1).unwrap();
    {
        let mut state = display.state.borrow_mut();
        state.count = Some(256);
        state.page_serial = 1;
        state.pages.push(PresentedPage {
            rows,
            page,
            positions,
            stamp,
        });
        state.phase = Phase::Idle;
    }
    (display, stamp)
}

#[test]
fn collection_models_cold_queue_rows_share_placeholder_without_action_authority() {
    let budget = PageBudget::new();
    let (display, _) = cached_display(&budget);
    let first = display.row_data(128).unwrap();
    assert_eq!(first.title, "Loading…");
    assert!(first.token.is_empty());
    assert!(display.capture_member(&first.token).is_none());
    for index in 128..256 {
        let cold = display.row_data(index).unwrap();
        assert_eq!(cold.title.as_str().as_ptr(), first.title.as_str().as_ptr());
        assert!(cold.relative_number.is_empty());
        assert!(!cold.current);
    }
    assert!(display.row_data(256).is_none());
    display.suspend_projection();
    assert!(display.row_data(128).is_none());
}

#[test]
fn queue_repair_retained_display_never_grants_follow_during_idle_or_geometry_change() {
    let budget = PageBudget::new();
    let (display, stamp) = cached_display(&budget);
    let a = CollectionMember { track: track(2), ordinal: 1 };
    display.bind_observation(Some(stamp), Some(a), Some(a));
    let before = (0..3).map(|i| display.row_data(i).unwrap()).collect::<Vec<_>>();
    let mut follow = queue_follow::QueueFollow::default();
    follow.observe(display.current_target(), true, 1, 0);
    assert!(follow.take_demand(0).is_some());
    assert!(follow.manual_activity(1, 1));
    // B is admitted but unconsumed: A remains a qualified display fact only.
    display.bind_observation(Some(stamp), Some(a), None);
    follow.observe(display.current_target(), true, 2, 500);
    assert!(follow.take_demand(1001).is_none(), "Retained A cannot reveal at idle expiry after resize");
    assert!(display.current_target().is_none());
    assert!(display.has_current());
    for (i, old) in before.iter().enumerate() {
        let row = display.row_data(i).unwrap();
        assert_eq!(row.token, old.token);
        assert_eq!(row.relative_number, old.relative_number);
        assert_eq!(row.current, old.current);
    }
    let b = CollectionMember { track: track(3), ordinal: 2 };
    display.bind_observation(Some(stamp), Some(b), Some(b));
    let target = display.current_target().unwrap();
    follow.observe(Some(target), true, 2, 1002);
    assert_eq!(follow.take_demand(1002).unwrap().target, target);
    assert!(follow.take_demand(1003).is_none());
    assert_eq!(display.row_data(2).unwrap().relative_number.as_str(), "0");
}

#[test]
fn queue_repair_pending_dense_rank_keeps_last_proved_number_lane() {
    let budget = PageBudget::new();
    let (display, stamp) = cached_display(&budget);
    let a = CollectionMember { track: track(2), ordinal: 1 };
    display.bind_observation(Some(stamp), Some(a), Some(a));
    let labels = display.number_labels();
    let token = display.row_data(1).unwrap().token;
    let b = CollectionMember { track: track(200), ordinal: 299 };
    display.bind_observation(Some(stamp), Some(b), Some(b));
    assert!(display.has_current(), "Pending exact dense rank must not collapse the number/title lane");
    assert_eq!(display.number_labels(), labels);
    assert_eq!(display.row_data(1).unwrap().token, token);
    assert!(display.row_data(1).unwrap().current);
    assert!(display.current_target().is_none(), "Old presented A cannot supply B's follow rank");
    let (local, request) = display.next().unwrap();
    assert!(matches!(request, Request::BeginRank { track: id, .. } if id == b.track));
    // A newer exact cached C wins before the original B rank reply arrives.
    let c = CollectionMember { track: track(4), ordinal: 3 };
    display.bind_observation(Some(stamp), Some(c), Some(c));
    display.accept(local, Payload::Scan(None)).unwrap();
    assert_eq!(display.current_target().unwrap().member, c);
    assert_eq!(display.row_data(3).unwrap().relative_number.as_str(), "0");
    display.bind_observation(None, None, None);
    assert!(!display.has_current());
    assert_eq!(budget.metrics().used_slots, 0);
}

#[test]
fn captured_member_tokens_survive_current_only_rebase_but_not_hide_recycle_or_stamp() {
    let budget = PageBudget::new();
    let (display, stamp) = cached_display(&budget);
    let token = display.row_data(1).unwrap().token;
    let member = CollectionMember {
        track: track(2),
        ordinal: 1,
    };
    assert_eq!(
        display.capture_member(token.as_str()),
        Some((stamp, member))
    );
    assert!(budget.metrics().external_payload_bytes > 0);
    display.bind(Some(stamp), Some(member));
    let target = display.current_target().unwrap();
    assert_eq!(target.rank, 1);
    assert_eq!(
        display.capture_member(token.as_str()),
        Some((stamp, member))
    );
    display.suspend_projection();
    assert!(display.capture_member(token.as_str()).is_none());
    display.resume_projection(Some(stamp), Some(member));
    assert!(
        display.capture_member(token.as_str()).is_none(),
        "Hidden token cannot revive"
    );
    assert_ne!(display.current_target().unwrap().epoch, target.epoch);
    let shown = display.row_data(1).unwrap().token;
    assert_eq!(
        display.capture_member(shown.as_str()),
        Some((stamp, member))
    );
    display.viewport([128, 256]);
    assert!(display.capture_member(shown.as_str()).is_none());
    display.bind(None, None);
    assert_eq!(budget.metrics().used_slots, 0);
    assert_eq!(budget.metrics().external_payload_bytes, 0);
}

#[test]
fn stamp_and_source_changes_retire_cached_rank_and_all_page_owners() {
    for source_change in [false, true] {
        let budget = PageBudget::new();
        let (display, mut stamp) = cached_display(&budget);
        let current = Some(CollectionMember {
            track: track(2),
            ordinal: 1,
        });
        display.bind(Some(stamp), current);
        assert_eq!(display.state.borrow().current_rank, Some(1));
        assert!(display.row_data(1).unwrap().current);
        let epoch = display.state.borrow().epoch;
        display.bind(Some(stamp), current);
        assert_eq!(display.state.borrow().epoch, epoch);
        if source_change {
            stamp.library_revision += 1;
        } else {
            stamp.revision += 1;
        }
        display.bind(Some(stamp), current);
        assert_eq!(display.row_count(), 0);
        assert!(!display.has_current());
        assert_eq!(budget.metrics().used_slots, 0);
        assert!(matches!(display.next().unwrap().1, Request::Count(s) if s == stamp));
    }
}

#[test]
fn late_rank_cannot_clear_new_retained_current_or_replay_its_scan() {
    let budget = PageBudget::new();
    let (display, stamp) = cached_display(&budget);
    display.bind(
        Some(stamp),
        Some(CollectionMember {
            track: track(200),
            ordinal: 199,
        }),
    );
    let (old, request) = display.next().unwrap();
    assert!(matches!(request, Request::BeginRank { track: id, .. } if id == track(200)));
    display.bind(
        Some(stamp),
        Some(CollectionMember {
            track: track(2),
            ordinal: 1,
        }),
    );
    assert_eq!(display.state.borrow().current_rank, Some(1));
    assert!(display.next().is_none(), "Drain the original reply first");
    display.accept(old, Payload::Scan(None)).unwrap();
    assert_eq!(display.state.borrow().current_rank, Some(1));
    assert!(display.row_data(1).unwrap().current);
    assert_eq!(display.row_data(0).unwrap().relative_number.as_str(), "-1");
    assert_eq!(budget.metrics().used_slots, 1);
    display.bind(None, None);
    assert_eq!(budget.metrics().used_slots, 0);
}

#[test]
fn current_rebase_drains_old_rich_reply_and_releases_only_assembly() {
    let budget = PageBudget::new();
    let (display, stamp) = cached_display(&budget);
    {
        let mut state = display.state.borrow_mut();
        state.phase = Phase::Load {
            target: 128,
            after: Some(127),
        };
    }
    let (old, request) = display.next().unwrap();
    assert!(matches!(request, Request::RichMembers { .. }));
    let mut incoming = budget.reserve().unwrap();
    for id in 129..=256 {
        incoming.push_projection(track(id), "Late", "", "").unwrap();
    }
    let payload = Payload::RichMembers {
        stamp,
        page: incoming.finish_at(PageStamp::default(), 0),
        positions: (128..256).collect(),
        next_after: None,
        inspected: 128,
    };
    assert_eq!(budget.metrics().used_slots, 3);
    display.bind(
        Some(stamp),
        Some(CollectionMember {
            track: track(2),
            ordinal: 1,
        }),
    );
    assert_eq!(budget.metrics().used_slots, 2);
    display.accept(old, payload).unwrap();
    assert_eq!(budget.metrics().used_slots, 1);
    assert_eq!(display.state.borrow().pages.len(), 1);
    assert_eq!(display.row_count(), 256);
    assert_eq!(display.row_data(0).unwrap().title.as_str(), "Title 1");
    assert!(display.row_data(1).unwrap().current);
    assert_eq!(display.row_data(128).unwrap().title.as_str(), "Loading…");
    assert!(budget.metrics().high_used_slots <= 4);
    display.bind(None, None);
    assert_eq!(budget.metrics().used_slots, 0);
}

#[test]
fn cached_count_hit_skips_scan_and_miss_preserves_bounded_fallback() {
    let budget = PageBudget::new();
    let (display, stamp) = cached_display(&budget);
    display.bind(None, None);
    display.bind(Some(stamp), None);
    let (hit, r) = display.next().unwrap();
    assert!(matches!(r, Request::Count(s) if s == stamp));
    display
        .accept(hit, Payload::OptionalNumber(Some(256)))
        .unwrap();
    assert_eq!(display.row_count(), 256);
    assert!(matches!(
        display.next().unwrap().1,
        Request::RichMembers { .. }
    ));
    display.bind(None, None);
    // Drain the already-owned rich request before the next count epoch.
    let old = display.state.borrow().pending.as_ref().unwrap().local;
    display.accept(old, Payload::Done).unwrap();
    display.bind(Some(stamp), None);
    let (miss, _) = display.next().unwrap();
    display.accept(miss, Payload::OptionalNumber(None)).unwrap();
    assert_eq!(display.row_count(), 0);
    assert!(matches!(display.next().unwrap().1, Request::BeginCount(s) if s == stamp));
    display.bind(None, None);
    assert_eq!(budget.metrics().used_slots, 0);
}

#[test]
fn cached_count_invalid_late_and_failure_never_become_zero_or_retry() {
    let budget = PageBudget::new();
    let (display, stamp) = cached_display(&budget);
    display.bind(None, None);
    display.bind(Some(stamp), None);
    let (old, _) = display.next().unwrap();
    let mut fresh = stamp;
    fresh.library_revision += 1;
    display.bind(Some(fresh), None);
    display
        .accept(old, Payload::OptionalNumber(Some(1)))
        .unwrap();
    assert_eq!(display.state.borrow().count, None);
    let (invalid, _) = display.next().unwrap();
    assert!(
        display
            .accept(invalid, Payload::OptionalNumber(Some(i32::MAX as u64 + 1)))
            .is_err()
    );
    assert!(display.next().is_none());
    assert!(display.error().is_some());
    display.bind(Some(stamp), None);
    let (failed, _) = display.next().unwrap();
    assert!(display.failed(failed, "Stale source"));
    assert_eq!(display.state.borrow().count, None);
    assert!(display.next().is_none());
}

#[test]
fn suspended_queue_reuses_exact_stamp_hides_rows_and_eviction_frees_lease() {
    let budget = PageBudget::new();
    let (display, stamp) = cached_display(&budget);
    let current = Some(CollectionMember {
        track: track(2),
        ordinal: 1,
    });
    display.bind(Some(stamp), current);
    let old_page = Arc::as_ptr(&display.state.borrow().pages[0].page);
    assert_eq!(display.number_labels().first().unwrap().as_str(), "-1");
    display.suspend_projection();
    assert_eq!(display.row_count(), 0);
    assert!(display.row_data(0).is_none());
    assert!(!display.busy());
    assert!(!display.has_current());
    assert!(display.next().is_none());
    assert!(display.number_labels().is_empty());
    assert_eq!(budget.metrics().used_slots, 1);
    display.resume_projection(Some(stamp), current);
    assert_eq!(Arc::as_ptr(&display.state.borrow().pages[0].page), old_page);
    assert!(display.row_data(1).unwrap().current);
    assert_eq!(display.state.borrow().current_rank, Some(1));
    display.suspend_projection();
    let other: Vec<_> = (0..3).map(|_| budget.reserve().unwrap()).collect();
    assert!(budget.reserve().is_err());
    display.evict_suspended_projection();
    let replacement = budget.reserve().unwrap();
    assert_eq!(budget.metrics().used_slots, 4);
    drop(replacement);
    drop(other);
    display.resume_projection(Some(stamp), current);
    assert_eq!(display.state.borrow().current_rank, Some(1));
    assert_eq!(display.row_count(), 256);
    assert!(matches!(
        display.next().unwrap().1,
        Request::RichMembers { .. }
    ));
    display.bind(None, None);
    assert_eq!(budget.metrics().used_slots, 0);
}

#[test]
fn suspended_queue_drains_old_request_and_new_stamp_retires_retention() {
    let budget = PageBudget::new();
    let (display, stamp) = cached_display(&budget);
    let (late, _) = display.next().unwrap();
    display.suspend_projection();
    display.accept(late, Payload::Done).unwrap();
    assert!(display.next().is_none());
    let mut new_stamp = stamp;
    new_stamp.revision += 1;
    display.resume_projection(Some(new_stamp), None);
    assert_eq!(display.row_count(), 0);
    assert_eq!(budget.metrics().used_slots, 0);
    assert!(matches!(display.next().unwrap().1, Request::Count(s) if s == new_stamp));
}

fn number_metric_text(display: &QueueDisplay) -> Option<String> {
    display.take_number_labels().map(|labels| {
        labels
            .iter()
            .map(|label| label.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    })
}

fn metric_incoming_page(budget: &PageBudget, stamp: CollectionStamp) -> Payload {
    let mut incoming = budget.reserve().unwrap();
    for id in 129..=256 {
        incoming.push_projection(track(id), "Next", "", "").unwrap();
    }
    Payload::RichMembers {
        stamp,
        page: incoming.finish_at(PageStamp::default(), 0),
        positions: (128..256).collect(),
        next_after: None,
        inspected: 128,
    }
}

#[test]
fn number_metric_stable_turns_page_eviction_rebase_and_visibility() {
    let budget = PageBudget::new();
    let empty = QueueDisplay::new(budget.clone());
    assert_eq!(number_metric_text(&empty).as_deref(), Some(""));
    assert!(number_metric_text(&empty).is_none());
    let (display, stamp) = cached_display(&budget);
    let mut current = Some(CollectionMember {
        track: track(2),
        ordinal: 1,
    });
    display.bind(Some(stamp), current);
    let first = number_metric_text(&display).unwrap();
    assert_eq!(first.lines().count(), 128);
    assert_eq!(first.lines().next(), Some("-1"));
    for _ in 0..100 {
        display.bind(Some(stamp), current);
        display.viewport([0, 128]);
        assert!(number_metric_text(&display).is_none());
    }
    display.state.borrow_mut().phase = Phase::Load {
        target: 128,
        after: Some(127),
    };
    let (local, _) = display.next().unwrap();
    display
        .accept(local, metric_incoming_page(&budget, stamp))
        .unwrap();
    let two = number_metric_text(&display).unwrap();
    assert_eq!(two.lines().count(), 256);
    assert_eq!(two.lines().last(), Some("254"));
    display.viewport([128, 256]);
    let one = number_metric_text(&display).unwrap();
    assert_eq!(one.lines().count(), 128);
    assert_eq!(one.lines().next(), Some("127"));
    current = Some(CollectionMember {
        track: track(200),
        ordinal: 199,
    });
    display.bind(Some(stamp), current);
    let rebased = number_metric_text(&display).unwrap();
    assert_eq!(rebased.lines().next(), Some("-71"));
    assert_eq!(rebased.lines().last(), Some("56"));
    display.suspend_projection();
    assert_eq!(number_metric_text(&display).as_deref(), Some(""));
    assert!(number_metric_text(&display).is_none());
    display.resume_projection(Some(stamp), current);
    assert_eq!(
        number_metric_text(&display).as_deref(),
        Some(rebased.as_str())
    );
    assert!(number_metric_text(&display).is_none());
    display.suspend_projection();
    display.evict_suspended_projection();
    assert_eq!(number_metric_text(&display).as_deref(), Some(""));
    display.resume_projection(Some(stamp), current);
    assert_eq!(number_metric_text(&display).as_deref(), Some(""));
    display.bind(None, None);
    assert_eq!(number_metric_text(&display).as_deref(), Some(""));
    assert!(number_metric_text(&display).is_none());
    assert_eq!(budget.metrics().used_slots, 0);
}

#[test]
fn number_metric_stamp_replacement_drains_late_page_without_republication() {
    let budget = PageBudget::new();
    let (display, mut stamp) = cached_display(&budget);
    display.bind(
        Some(stamp),
        Some(CollectionMember {
            track: track(2),
            ordinal: 1,
        }),
    );
    assert!(!number_metric_text(&display).unwrap().is_empty());
    display.state.borrow_mut().phase = Phase::Load {
        target: 128,
        after: Some(127),
    };
    let (late, _) = display.next().unwrap();
    let incoming = metric_incoming_page(&budget, stamp);
    stamp.library_revision += 1;
    display.bind(Some(stamp), None);
    assert_eq!(number_metric_text(&display).as_deref(), Some(""));
    display.accept(late, incoming).unwrap();
    assert!(number_metric_text(&display).is_none());
    assert_eq!(budget.metrics().used_slots, 0);
    stamp.revision += 1;
    display.bind(Some(stamp), None);
    assert_eq!(number_metric_text(&display).as_deref(), Some(""));
    display.bind(Some(stamp), None);
    assert!(number_metric_text(&display).is_none());
}

#[test]
fn native_hidden_large_queue_releases_extra_pages_and_drains_original_reply() {
    let budget = PageBudget::new();
    let (display, stamp) = cached_display(&budget);
    let current = Some(CollectionMember { track: track(2), ordinal: 1 });
    display.bind(Some(stamp), current);
    display.state.borrow_mut().count = Some(1_000_000);
    display.state.borrow_mut().phase = Phase::Load { target: 128, after: Some(127) };
    let (local, _) = display.next().unwrap();
    display.accept(local, metric_incoming_page(&budget, stamp)).unwrap();
    assert_eq!(display.row_count(), 1_000_000);
    assert_eq!(budget.metrics().used_slots, 2);
    let token = display.row_data(1).unwrap().token;
    let old_target = display.current_target().unwrap();
    // Retain the original in-flight response independently of the assembly.
    display.state.borrow_mut().phase = Phase::Load { target: 256, after: Some(255) };
    let (late, _) = display.next().unwrap();
    let incoming = metric_incoming_page(&budget, stamp);
    assert_eq!(budget.metrics().used_slots, 4);
    assert!(display.set_window_active(false));
    assert!(!display.set_window_active(false));
    assert!(!display.projection_visible());
    assert_eq!(display.row_count(), 0);
    assert!(display.current_target().is_none());
    assert!(!display.demand_follow(old_target));
    assert!(display.capture_member(&token).is_none());
    assert_eq!(budget.metrics().used_slots, 2, "One retained page and the original incoming owner");
    display.resume_projection(Some(stamp), current);
    assert_eq!(display.row_count(), 0, "Content-view resume cannot bypass native hiding");
    assert!(display.next().is_none());
    display.accept(late, incoming).unwrap();
    assert_eq!(budget.metrics().used_slots, 1);
    assert!(display.error().is_none());
    assert!(display.set_window_active(true));
    assert_eq!(display.row_count(), 0, "Activation awaits a current presentation turn");
    display.resume_projection(Some(stamp), current);
    assert_eq!(display.row_count(), 1_000_000);
    assert!(!display.demand_follow(old_target));
    assert!(display.capture_member(&token).is_none());
    assert_eq!(display.state.borrow().count, Some(1_000_000));
    assert_eq!(display.state.borrow().current, current);
    display.bind(None, None);
    assert_eq!(budget.metrics().used_slots, 0);
    assert_eq!(budget.metrics().external_payload_bytes, 0);
}

#[test]
fn suspended_current_changes_defer_labels_until_latest_authoritative_resume() {
    let budget = PageBudget::new();
    let (display, stamp) = cached_display(&budget);
    let first = Some(CollectionMember { track: track(2), ordinal: 1 });
    display.bind(Some(stamp), first);
    let original = display.state.borrow().pages[0].rows.clone();
    let old_page = Arc::as_ptr(&display.state.borrow().pages[0].page);
    display.set_window_active(false);
    for id in 3..=128 {
        let current = Some(CollectionMember { track: track(id), ordinal: (id - 1) as u64 });
        display.resume_observation(Some(stamp), current, current);
        let s = display.state.borrow();
        assert_eq!(s.current_rank, Some((id - 1) as u64));
        assert_eq!(s.presentation, current.map(|m| (m, (id - 1) as u64)));
        for (row, before) in s.pages[0].rows.iter().zip(&original) {
            assert_eq!(row.relative_number.as_str().as_ptr(), before.relative_number.as_str().as_ptr());
            assert_eq!(row.relative_number, before.relative_number);
            assert_eq!(row.current, before.current);
        }
        assert!(s.pending.is_none());
    }
    let latest = Some(CollectionMember { track: track(128), ordinal: 127 });
    display.set_window_active(true);
    display.resume_observation(Some(stamp), latest, None);
    assert!(display.current_target().is_none(), "Display is not consumed-current authority");
    assert_eq!(Arc::as_ptr(&display.state.borrow().pages[0].page), old_page);
    for (index, before) in original.iter().enumerate() {
        let row = display.row_data(index).unwrap();
        assert_eq!(row.title.as_str().as_ptr(), before.title.as_str().as_ptr());
        assert_eq!(row.relative_number.as_str(), (index as i64 - 127).to_string());
        assert_eq!(row.current, index == 127);
        assert_ne!(row.token, before.token);
        assert!(display.capture_member(&before.token).is_none());
        assert_eq!(display.capture_member(&row.token).unwrap().1,
            CollectionMember { track: track(index as i64 + 1), ordinal: index as u64 });
    }
    display.bind_observation(Some(stamp), latest, latest);
    assert_eq!(display.current_target().unwrap().rank, 127);
    // Clearing current while hidden must also clear every retained flag/label.
    display.set_window_active(false);
    display.bind(Some(stamp), None);
    display.set_window_active(true);
    display.resume_projection(Some(stamp), None);
    for index in 0..128 {
        let row = display.row_data(index).unwrap();
        assert!(!row.current);
        assert!(row.relative_number.is_empty());
    }
    display.bind(None, None);
    assert_eq!(budget.metrics().used_slots, 0);
}

#[test]
fn membership_rebind_rehydrated_rows_publish_same_current_and_rank() {
    // Every full-stamp component and an explicit unbind retire the previous
    // row projection, even if the eventual display member/rank are identical.
    for retirement in 0..5 {
        let budget = PageBudget::new();
        let (display, stamp) = cached_display(&budget);
        let current = Some(CollectionMember { track: track(2), ordinal: 1 });
        display.bind(Some(stamp), current);
        assert!(display.row_data(1).unwrap().current);
        assert_eq!(display.row_data(0).unwrap().relative_number.as_str(), "-1");
        let retired_token = display.row_data(1).unwrap().token;
        let mut replacement = stamp;
        match retirement {
            0 => replacement.revision += 1,
            1 => replacement.library_revision += 1,
            2 => replacement.generation = kouphonic::collections::MembershipGeneration::new(2).unwrap(),
            3 => replacement.id = kouphonic::collections::CollectionId::Queue(
                kouphonic::collections::QueueId::new(2).unwrap()),
            _ => display.bind(None, None),
        }
        display.bind(Some(replacement), None);
        assert_eq!(display.row_count(), 0);
        assert_eq!(budget.metrics().used_slots, 0);
        assert!(display.capture_member(&retired_token).is_none());
        let (count, request) = display.next().unwrap();
        assert!(matches!(request, Request::Count(s) if s == replacement));
        display.accept(count, Payload::OptionalNumber(Some(128))).unwrap();
        let (page, request) = display.next().unwrap();
        assert!(matches!(request, Request::RichMembers { stamp: s, after: None } if s == replacement));
        let mut incoming = budget.reserve().unwrap();
        for id in 1..=128 {
            incoming.push_projection(track(id), &format!("Replacement 曲 {id}"), "", "").unwrap();
        }
        display.accept(page, Payload::RichMembers {
            stamp: replacement,
            page: incoming.finish_at(PageStamp::default(), 0),
            positions: (0..128).collect(),
            next_after: None,
            inspected: 128,
        }).unwrap();
        let rehydrated = (0..128).map(|i| display.row_data(i).unwrap()).collect::<Vec<_>>();
        assert!(rehydrated.iter().all(|row| !row.current && row.relative_number.is_empty()));
        assert!(display.next().is_none());
        // The same member and dense rank as the retired projection are first
        // displayed without acknowledged consumption, then acknowledged.
        display.bind_observation(Some(replacement), current, None);
        assert_eq!(display.row_data(0).unwrap().relative_number.as_str(), "-1",
            "Retirement case {retirement}: the new rows must receive the current projection");
        assert!(display.row_data(1).unwrap().current);
        assert!(display.current_target().is_none());
        assert_eq!(display.take_number_labels().unwrap().len(), 128);
        for (index, before) in rehydrated.iter().enumerate() {
            let row = display.row_data(index).unwrap();
            assert_eq!(row.title.as_str(), format!("Replacement 曲 {}", index + 1));
            assert_eq!(row.title.as_str().as_ptr(), before.title.as_str().as_ptr());
            assert_eq!(row.token, before.token);
            assert_eq!(row.relative_number.as_str(), (index as i64 - 1).to_string());
            assert_eq!(row.current, index == 1);
            assert_eq!(display.capture_member(&row.token), Some((replacement,
                CollectionMember { track: track(index as i64 + 1), ordinal: index as u64 })));
        }
        assert!(display.capture_member(&retired_token).is_none());
        let number = display.row_data(0).unwrap().relative_number;
        display.bind_observation(Some(replacement), current, current);
        assert_eq!(display.current_target().unwrap().rank, 1);
        assert!(display.next().is_none());
        assert_eq!(display.row_data(0).unwrap().relative_number.as_str().as_ptr(), number.as_str().as_ptr());
        assert!(display.take_number_labels().is_none());
        display.bind(None, None);
        assert_eq!(budget.metrics().used_slots, 0);
        assert_eq!(budget.metrics().external_payload_bytes, 0);
    }
}
