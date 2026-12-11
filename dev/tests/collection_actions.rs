//! Generated isolated roots only. State tests use the production store/VFS;
//! the worker test separately checks cancellation and actual reserved service.
use super::*;
use crate::collections::selection::{MemberOrder, Source};
use crate::query::{Direction, Query};
use crate::worker::collections::{Request as CRequest, Response as CResponse};
use crate::{database::tests::seed, test_support::Sandbox};

const OWNER: u64 = 42;
#[test]
fn settings_library_integration_track_capture_shuffle_is_bounded_and_preserves_collection_identity()
{
    let (_sb, db, mut state) = fixture("track-capture-shuffle", 300);
    let original = playlist(&db, &[1, 2, 3]);
    let scope = open(&mut state, &db, songs(Direction::Ascending));
    let expected = (1..=300).collect::<Vec<_>>();
    let capture = checked(&mut state, &db, scope, &expected);
    let token = match state
        .action_step(
            &db,
            OWNER,
            Request::AdmitOrdered {
                capture,
                destination: Destination::CreatePlaylist(name("Shuffled")),
                order: TrackOrder::Shuffle { seed: 42 },
            },
        )
        .unwrap()
    {
        Response::Admitted(t) => t,
        _ => panic!(),
    };
    retire_scope(&mut state, &db, scope);
    prepare(&mut state, &db, token);
    let shuffled = published(&mut state, &db, token);
    let ordered = members(&db, shuffled);
    assert_ne!(ordered, expected);
    let mut sorted = ordered;
    sorted.sort();
    assert_eq!(sorted, expected);
    assert_eq!(members(&db, original), [1, 2, 3]);
    assert_ne!(shuffled.id, original.id);
    state
        .action_step(&db, OWNER, Request::Retire(token))
        .unwrap();
    db.close().unwrap();
}
fn track(id: i64) -> TrackId {
    TrackId::new(id).unwrap()
}

#[test]
fn collection_actions_editing_ordered_chunks_keep_captured_order_and_boundaries() {
    for count in [256, 260] {
        let (_sandbox, db, mut state) = fixture("action-ordered-batch-control", count);
        let scope = open(&mut state, &db, songs(Direction::Descending));
        let expected = (1..=count as i64).rev().collect::<Vec<_>>();
        let capture = checked(&mut state, &db, scope, &expected);
        let token = admit(&mut state, &db, capture, Destination::CreatePlaylist(name("Ordered 音楽")));
        retire_scope(&mut state, &db, scope);
        let mut chunks = Vec::new();
        while state.action.as_ref().unwrap().phase == Phase::Capture {
            let (result, calls, bytes) = crate::performance_support::allocations(||
                state.action_step(&db, OWNER, Request::Continue(token)));
            let Response::Progress { inspected, .. } = result.unwrap() else { panic!() };
            println!("collection_actions_editing ordered count={count} chunk={} inspected={inspected} rust_calls={calls} rust_requested_bytes={bytes}", chunks.len());
            chunks.push(inspected);
        }
        assert_eq!(chunks, [128, 128, count - 256]);
        prepare(&mut state, &db, token);
        let stamp = published(&mut state, &db, token);
        assert_eq!(members(&db, stamp), expected);
        state.action_step(&db, OWNER, Request::Retire(token)).unwrap();
        reclaim(&db);
        db.close().unwrap();
    }
}

#[test]
fn collection_actions_editing_shuffle_rolls_back_keys_and_feed_with_original_owner() {
    let (_sandbox, db, mut state) = fixture("action-shuffled-batch-control", 260);
    let scope = open(&mut state, &db, songs(Direction::Descending));
    let ids = (1..=260).collect::<Vec<_>>();
    let capture = checked(&mut state, &db, scope, &ids);
    let token = match state.action_step(&db, OWNER, Request::AdmitOrdered {
        capture, destination: Destination::CreatePlaylist(name("Shuffled 音楽")),
        order: TrackOrder::Shuffle { seed: 42 },
    }).unwrap() { Response::Admitted(t) => t, _ => panic!() };
    retire_scope(&mut state, &db, scope);
    let capture_id = state.action.as_ref().unwrap().capture;
    db.action_test_connection().execute_batch("CREATE TEMP TRIGGER action_key_failure BEFORE UPDATE OF sort_key ON selection_rows WHEN new.track_id=127 BEGIN SELECT RAISE(ABORT,'generated late key failure'); END").unwrap();
    assert!(state.action_step(&db, OWNER, Request::Continue(token)).is_err());
    assert_eq!(state.action.as_ref().unwrap().phase, Phase::Shuffle);
    assert_eq!(state.action.as_ref().unwrap().after, None);
    assert_eq!(db.action_test_connection().query_row("SELECT count(*) FROM selection_rows WHERE set_id=?1 AND ranked=1", [capture_id], |r| r.get::<_, usize>(0)).unwrap(),260);
    db.action_test_connection().execute_batch("DROP TRIGGER temp.action_key_failure").unwrap();
    let mut chunks = Vec::new();
    while state.action.as_ref().unwrap().phase == Phase::Shuffle {
        let (result,calls,bytes) = crate::performance_support::allocations(|| state.action_step(&db, OWNER, Request::Continue(token)));
        let Response::Progress { inspected, .. } = result.unwrap() else { panic!() };
        println!("collection_actions_editing shuffle chunk={} inspected={inspected} rust_calls={calls} rust_requested_bytes={bytes}",chunks.len());
        chunks.push(inspected);
    }
    assert_eq!(chunks,[128,128,4]);
    let first_tail: i64 = db.action_test_connection().query_row("SELECT track_id FROM selection_rows WHERE set_id=?1 ORDER BY sort_key,tie LIMIT 1 OFFSET 127", [capture_id], |r|r.get(0)).unwrap();
    db.action_test_connection().execute_batch(&format!("CREATE TEMP TRIGGER action_feed_failure BEFORE UPDATE OF ranked ON selection_rows WHEN new.ranked=1 AND new.track_id={first_tail} BEGIN SELECT RAISE(ABORT,'generated late feed failure'); END")).unwrap();
    assert!(state.action_step(&db, OWNER, Request::Continue(token)).is_err());
    assert_eq!(state.action.as_ref().unwrap().phase, Phase::OrderedCapture);
    assert_eq!(db.action_test_connection().query_row("SELECT count(*) FROM selection_rows WHERE set_id=?1 AND ranked=0", [capture_id], |r|r.get::<_,usize>(0)).unwrap(),260);
    let counters = db.action_test_connection().query_row("SELECT physical_count,next_ordinal,live_count FROM collection_generations WHERE id=?1", [token.0.draft.0.get()], |r|Ok((r.get::<_,usize>(0)?,r.get::<_,usize>(1)?,r.get::<_,usize>(2)?))).unwrap();
    assert_eq!(counters,(0,0,0));
    assert_eq!(db.action_test_connection().query_row("SELECT count(*) FROM collection_members WHERE generation=?1",[token.0.draft.0.get()],|r|r.get::<_,usize>(0)).unwrap(),0);
    db.action_test_connection().execute_batch("DROP TRIGGER temp.action_feed_failure").unwrap();
    chunks.clear();
    while state.action.as_ref().unwrap().phase == Phase::OrderedCapture {
        let (result,calls,bytes) = crate::performance_support::allocations(|| state.action_step(&db, OWNER, Request::Continue(token)));
        let Response::Progress { inspected, .. } = result.unwrap() else { panic!() };
        println!("collection_actions_editing shuffled_feed chunk={} inspected={inspected} rust_calls={calls} rust_requested_bytes={bytes}",chunks.len());
        chunks.push(inspected);
    }
    assert_eq!(chunks,[128,128,4]);
    // Compare with the captured SQL key/tie order, independently of feed cursors.
    let expected = db.action_test_connection().prepare("SELECT track_id FROM selection_rows WHERE set_id=?1 ORDER BY sort_key,tie").unwrap().query_map([capture_id],|r|r.get::<_,i64>(0)).unwrap().collect::<Result<Vec<_>,_>>().unwrap();
    prepare(&mut state, &db, token);
    let stamp = published(&mut state, &db, token);
    assert_eq!(members(&db,stamp),expected);
    let mut sorted = expected;
    sorted.sort();
    assert_eq!(sorted,ids);
    state.action_step(&db, OWNER, Request::Retire(token)).unwrap();
    reclaim(&db);
    db.close().unwrap();
}

#[test]
fn collection_actions_editing_empty_and_exact_shuffle_keep_terminal_receipts() {
    for count in [0, 256] {
        let (_sandbox, db, mut state) = fixture("action-shuffle-terminal-boundary", count);
        let scope = open(&mut state, &db, songs(Direction::Ascending));
        let ids = (1..=count as i64).collect::<Vec<_>>();
        let capture = checked(&mut state, &db, scope, &ids);
        let token = match state.action_step(&db, OWNER, Request::AdmitOrdered {
            capture, destination: Destination::CreatePlaylist(name("Terminal 音楽")),
            order: TrackOrder::Shuffle { seed: 42 },
        }).unwrap() { Response::Admitted(t) => t, _ => panic!() };
        retire_scope(&mut state, &db, scope);
        for phase in [Phase::Shuffle, Phase::OrderedCapture] {
            let mut chunks = Vec::new();
            while state.action.as_ref().unwrap().phase == phase {
                match state.action_step(&db, OWNER, Request::Continue(token)).unwrap() {
                    Response::Progress { inspected, .. } => chunks.push(inspected),
                    _ => panic!(),
                }
            }
            assert_eq!(chunks, if count == 0 { vec![0] } else { vec![128,128,0] });
        }
        prepare(&mut state, &db, token);
        let prepared = match state.action_step(&db, OWNER, Request::Prepared(token)).unwrap() {
            Response::Prepared(prepared) => prepared, _ => panic!(),
        };
        assert_eq!(prepared.count, count as u64);
        assert_eq!(prepared.first.is_none(), count == 0);
        let stamp = published(&mut state, &db, token);
        let actual = members(&db,stamp);
        assert_eq!(actual.first().copied(), prepared.first.map(TrackId::get));
        let mut sorted = actual;
        sorted.sort();
        assert_eq!(sorted,ids);
        state.action_step(&db, OWNER, Request::Retire(token)).unwrap();
        reclaim(&db);
        db.close().unwrap();
    }
}
fn name(s: &str) -> CollectionName {
    CollectionName::new(s).unwrap()
}
fn fixture(label: &str, count: usize) -> (Sandbox, Database, State) {
    let sandbox = Sandbox::new(label);
    let db = Database::open(sandbox.paths.clone()).unwrap();
    seed(&db, count).unwrap();
    (sandbox, db, State::default())
}
fn songs(direction: Direction) -> Source {
    Source::Songs(Query::new("", direction).unwrap())
}
fn selection(state: &mut State, db: &Database, request: selection::Request) -> selection::Response {
    match state.step(db, OWNER, CRequest::Selection(request)).unwrap() {
        CResponse::Selection(response) => response,
        _ => panic!(),
    }
}
fn open(state: &mut State, db: &Database, source: Source) -> selection::ScopeToken {
    match selection(
        state,
        db,
        selection::Request::OpenScope {
            source,
            query_epoch: 10,
            display_epoch: 20,
        },
    ) {
        selection::Response::Scope { token, .. } => token,
        _ => panic!(),
    }
}
fn open_capture(
    state: &mut State,
    db: &Database,
    scope: selection::ScopeToken,
    row: Option<i64>,
) -> selection::CaptureToken {
    match selection(
        state,
        db,
        selection::Request::OpenCapture {
            token: scope,
            kind: row.map_or(selection::CaptureKind::Checked, |id| {
                selection::CaptureKind::SingleRow(track(id))
            }),
        },
    ) {
        selection::Response::Capture(token) => token,
        _ => panic!(),
    }
}
fn checked(
    state: &mut State,
    db: &Database,
    scope: selection::ScopeToken,
    tracks: &[i64],
) -> selection::CaptureToken {
    for &id in tracks {
        selection(
            state,
            db,
            selection::Request::Click {
                token: scope,
                track: track(id),
                checked: true,
                shift: false,
            },
        );
    }
    let capture = open_capture(state, db, scope, None);
    for _ in 0..100 {
        if let selection::Response::Progress(progress) =
            selection(state, db, selection::Request::BuildCapture(capture))
        {
            assert!(progress.inspected <= 128);
            if progress.complete {
                return capture;
            }
        } else {
            panic!()
        }
    }
    panic!("capture did not complete")
}
fn admit(
    state: &mut State,
    db: &Database,
    capture: selection::CaptureToken,
    destination: Destination,
) -> ActionToken {
    match state
        .action_step(
            db,
            OWNER,
            Request::Admit {
                capture,
                destination,
            },
        )
        .unwrap()
    {
        Response::Admitted(token) => token,
        _ => panic!(),
    }
}
fn prepare(state: &mut State, db: &Database, token: ActionToken) {
    for _ in 0..100 {
        match state
            .action_step(db, OWNER, Request::Continue(token))
            .unwrap()
        {
            Response::Progress { phase, inspected } => {
                assert!(inspected <= 128);
                if phase == Phase::Prepared {
                    return;
                }
            }
            _ => panic!(),
        }
    }
    panic!("action did not complete")
}
fn published(state: &mut State, db: &Database, token: ActionToken) -> CollectionStamp {
    match state
        .action_step(db, OWNER, Request::Publish(token))
        .unwrap()
    {
        Response::Published(stamp) => stamp,
        _ => panic!(),
    }
}
fn members(db: &Database, stamp: CollectionStamp) -> Vec<i64> {
    let mut result = Vec::new();
    let mut after = None;
    loop {
        let page = db.membership_page(stamp, after).unwrap();
        result.extend(page.rows.into_iter().map(|r| r.track.get()));
        after = page.next_after;
        if after.is_none() {
            return result;
        }
    }
}
fn playlist(db: &Database, ids: &[i64]) -> CollectionStamp {
    let mut stamp = db.create_playlist(name("Generated")).unwrap();
    for &id in ids {
        stamp = db.append_member(stamp, track(id)).unwrap();
    }
    stamp
}
fn retire_scope(state: &mut State, db: &Database, scope: selection::ScopeToken) {
    selection(state, db, selection::Request::RetireScope(scope));
}
fn reclaim(db: &Database) {
    for _ in 0..100 {
        let progress = db.cleanup_selection_chunk().unwrap();
        assert!(progress.removed_rows <= 128);
        if !progress.pending {
            return;
        }
    }
    panic!()
}

#[test]
fn action_admission_transfers_capture_across_navigation_and_sole_draft() {
    let (_sandbox, db, mut state) = fixture("action-ownership", 4);
    let scope = open(&mut state, &db, songs(Direction::Ascending));
    let capture = open_capture(&mut state, &db, scope, Some(3));
    let token = admit(
        &mut state,
        &db,
        capture,
        Destination::CreatePlaylist(name("New")),
    );
    assert!(
        state
            .step(
                &db,
                OWNER,
                CRequest::Begin(SnapshotDestination::CreatePlaylist(name("Competing")))
            )
            .is_err()
    );
    assert!(
        state
            .step(
                &db,
                OWNER,
                CRequest::Prepare {
                    token: token.0,
                    tracks: TrackBatch::new(&[track(2)]).unwrap()
                }
            )
            .is_err()
    );
    assert!(state.step(&db, OWNER, CRequest::Publish(token.0)).is_err());
    assert!(
        state
            .step(&db, OWNER, CRequest::RetireDraft(token.0))
            .is_err()
    );
    assert!(
        state
            .step(
                &db,
                OWNER,
                CRequest::Selection(selection::Request::RetireCapture(capture))
            )
            .is_err()
    );
    retire_scope(&mut state, &db, scope);
    reclaim(&db); // must not remove the transferred live capture
    let next = open(&mut state, &db, songs(Direction::Descending));
    let other = checked(&mut state, &db, next, &[1, 2, 4]);
    assert_ne!(other, capture);
    prepare(&mut state, &db, token);
    assert_eq!(db.playlist_count().unwrap(), 0); // create-and-add still invisible
    assert_eq!(
        match state
            .action_step(&db, OWNER, Request::Prepared(token))
            .unwrap()
        {
            Response::Prepared(prepared) => prepared,
            _ => panic!(),
        },
        PreparedAction {
            token,
            first: Some(track(3)),
            count: 1
        }
    );
    let stamp = published(&mut state, &db, token);
    assert_eq!(members(&db, stamp), [3]);
    assert!(
        matches!(state.action_step(&db, OWNER, Request::Retire(token)).unwrap(), Response::Outcome(SnapshotOutcome::Published(id)) if id==stamp.id)
    );
    assert!(
        state
            .action_step(&db, OWNER, Request::Continue(token))
            .is_err()
    );
    selection(&mut state, &db, selection::Request::RetireCapture(other));
    retire_scope(&mut state, &db, next);
    reclaim(&db);
    db.validate_selection_scratch().unwrap();
}

#[test]
fn action_append_keeps_old_order_then_captured_display_first_occurrences() {
    let (_sandbox, db, mut state) = fixture("action-append-order", 6);
    let base = playlist(&db, &[3, 1]);
    let scope = open(&mut state, &db, songs(Direction::Descending));
    let capture = checked(&mut state, &db, scope, &[1, 2, 3, 4, 6]);
    let token = admit(&mut state, &db, capture, Destination::Append(base));
    prepare(&mut state, &db, token);
    assert_eq!(members(&db, base), [3, 1]);
    let stamp = published(&mut state, &db, token);
    assert_eq!(members(&db, stamp), [3, 1, 6, 4, 2]);
    state
        .action_step(&db, OWNER, Request::Retire(token))
        .unwrap();
    retire_scope(&mut state, &db, scope);
    reclaim(&db);

    // Detail captures preserve actual stored order and its ordinal gaps.
    let stored = playlist(&db, &[5, 2, 1, 4]);
    let stored = db.remove_member(stored, track(2)).unwrap();
    let scope = open(
        &mut state,
        &db,
        Source::Members {
            stamp: stored,
            query: Query::new("", Direction::Ascending).unwrap(),
            order: MemberOrder::Stored,
        },
    );
    let capture = checked(&mut state, &db, scope, &[1, 4, 5]);
    let token = admit(
        &mut state,
        &db,
        capture,
        Destination::CreateQueue(name("Stored")),
    );
    prepare(&mut state, &db, token);
    assert_eq!(members(&db, published(&mut state, &db, token)), [5, 1, 4]);
    state
        .action_step(&db, OWNER, Request::Retire(token))
        .unwrap();
    retire_scope(&mut state, &db, scope);
    reclaim(&db);

    let scope = open(&mut state, &db, songs(Direction::Ascending));
    let capture = checked(&mut state, &db, scope, &[]);
    let token = admit(
        &mut state,
        &db,
        capture,
        Destination::CreatePlaylist(name("Empty")),
    );
    prepare(&mut state, &db, token);
    assert_eq!(
        match state
            .action_step(&db, OWNER, Request::Prepared(token))
            .unwrap()
        {
            Response::Prepared(prepared) => prepared,
            _ => panic!(),
        },
        PreparedAction {
            token,
            first: None,
            count: 0
        }
    );
    let stamp = published(&mut state, &db, token);
    assert!(members(&db, stamp).is_empty());
    state
        .action_step(&db, OWNER, Request::Retire(token))
        .unwrap();
}

#[test]
fn action_incomplete_stale_and_wrong_owner_inputs_never_transfer() {
    let (_sandbox, db, mut state) = fixture("action-input-guards", 300);
    let scope = open(&mut state, &db, songs(Direction::Ascending));
    let capture = open_capture(&mut state, &db, scope, None);
    assert!(
        state
            .action_step(
                &db,
                OWNER,
                Request::Admit {
                    capture,
                    destination: Destination::CreatePlaylist(name("Incomplete"))
                }
            )
            .is_err()
    );
    assert!(state.action.is_none() && state.draft.is_none());
    assert!(
        state
            .action_step(
                &db,
                OWNER + 1,
                Request::Admit {
                    capture,
                    destination: Destination::CreatePlaylist(name("Owner"))
                }
            )
            .is_err()
    );
    // Build is still allowed: failed admission did not take the menu capture.
    while !matches!(selection(&mut state, &db, selection::Request::BuildCapture(capture)), selection::Response::Progress(p) if p.complete)
    {
    }
    db.action_test_connection()
        .execute("UPDATE library_state SET revision=revision+1", [])
        .unwrap();
    assert!(
        state
            .action_step(
                &db,
                OWNER,
                Request::Admit {
                    capture,
                    destination: Destination::CreatePlaylist(name("Stale"))
                }
            )
            .is_err()
    );
    assert!(state.action.is_none() && state.draft.is_none());
    retire_scope(&mut state, &db, scope);
    assert_eq!(db.playlist_count().unwrap(), 0);
}

#[test]
fn action_source_pins_and_scratch_caps_survive_navigation_and_stale_cleanup() {
    let (_sandbox, db, mut state) = fixture("action-source-pin", 3);
    let source = playlist(&db, &[3, 1]);
    let scope = open(
        &mut state,
        &db,
        Source::Members {
            stamp: source,
            query: Query::new("", Direction::Ascending).unwrap(),
            order: MemberOrder::Stored,
        },
    );
    let capture = open_capture(&mut state, &db, scope, Some(1));
    let token = admit(
        &mut state,
        &db,
        capture,
        Destination::CreatePlaylist(name("Pending")),
    );
    retire_scope(&mut state, &db, scope);
    // Two more owners fill the original four-set cap, including retired scope.
    let next = open(&mut state, &db, songs(Direction::Ascending));
    let _other = open_capture(&mut state, &db, next, Some(2));
    retire_scope(&mut state, &db, next);
    assert!(
        state
            .step(
                &db,
                OWNER,
                CRequest::Selection(selection::Request::OpenScope {
                    source: songs(Direction::Ascending),
                    query_epoch: 2,
                    display_epoch: 2
                })
            )
            .is_err()
    );
    reclaim(&db); // removes retired navigation owners only
    db.delete_collection(source, db.collection_state().unwrap())
        .unwrap();
    assert_eq!(db.cleanup_collection_chunk().unwrap().removed_members, 0);
    assert!(
        state
            .action_step(&db, OWNER, Request::Continue(token))
            .is_err()
    );
    state
        .action_step(&db, OWNER, Request::Retire(token))
        .unwrap();
    assert_eq!(db.cleanup_collection_chunk().unwrap().removed_members, 2);
    reclaim(&db);
    db.validate_selection_scratch().unwrap();
}

#[test]
fn action_temporary_requires_explicit_application_publish_and_outcome_fence() {
    let (_sandbox, db, mut state) = fixture("action-temp-fence", 3);
    let old = db
        .begin_membership_snapshot(SnapshotDestination::ReplaceTemporary)
        .unwrap();
    db.stage_membership_chunk(old, &[track(1)]).unwrap();
    db.seal_membership_snapshot(old).unwrap();
    let old = db
        .publish_queue_snapshot(old, db.collection_state().unwrap(), None)
        .unwrap();
    let scope = open(&mut state, &db, songs(Direction::Ascending));
    let capture = open_capture(&mut state, &db, scope, Some(2));
    let token = admit(&mut state, &db, capture, Destination::Temporary);
    prepare(&mut state, &db, token);
    assert_eq!(members(&db, old), [1]);
    assert_eq!(
        match state
            .action_step(&db, OWNER, Request::Prepared(token))
            .unwrap()
        {
            Response::Prepared(prepared) => prepared,
            _ => panic!(),
        },
        PreparedAction {
            token,
            first: Some(track(2)),
            count: 1
        }
    );
    assert!(
        state
            .action_step(&db, OWNER, Request::Publish(token))
            .is_err()
    );
    let expected = db.collection_state().unwrap();
    let mut stale = expected;
    stale.session_revision += 1;
    assert!(
        state
            .action_step(
                &db,
                OWNER,
                Request::PublishQueue {
                    token,
                    expected: stale,
                    old: None
                }
            )
            .is_err()
    );
    assert!(
        state
            .action_step(
                &db,
                OWNER,
                Request::PublishQueue {
                    token,
                    expected,
                    old: None
                }
            )
            .is_err()
    ); // no blind replay
    assert!(matches!(
        state
            .action_step(&db, OWNER, Request::Outcome(token))
            .unwrap(),
        Response::Outcome(SnapshotOutcome::Sealed)
    ));
    let stamp = match state
        .action_step(
            &db,
            OWNER,
            Request::PublishQueue {
                token,
                expected,
                old: None,
            },
        )
        .unwrap()
    {
        Response::Published(s) => s,
        _ => panic!(),
    };
    assert_eq!(members(&db, stamp), [2]);
    assert_eq!(
        db.collection_state()
            .unwrap()
            .selected_queue
            .map(CollectionId::Queue),
        Some(stamp.id)
    );
    assert!(
        state
            .action_step(
                &db,
                OWNER,
                Request::PublishQueue {
                    token,
                    expected,
                    old: None
                }
            )
            .is_err()
    );
    assert!(
        matches!(state.action_step(&db, OWNER, Request::Retire(token)).unwrap(), Response::Outcome(SnapshotOutcome::Published(id)) if id==stamp.id)
    );
    assert_eq!(members(&db, stamp), [2]); // late cancellation cannot undo commit
}

#[test]
fn action_queue_cap_and_temporary_append_reject_without_taking_capture() {
    let (_sandbox, db, mut state) = fixture("action-destination-guards", 2);
    for _ in 0..MAX_USER_QUEUES {
        db.create_user_queue(name("Queue")).unwrap();
    }
    let temp = db
        .begin_membership_snapshot(SnapshotDestination::ReplaceTemporary)
        .unwrap();
    db.seal_membership_snapshot(temp).unwrap();
    let temp = db
        .publish_queue_snapshot(temp, db.collection_state().unwrap(), None)
        .unwrap();
    let scope = open(&mut state, &db, songs(Direction::Ascending));
    let capture = open_capture(&mut state, &db, scope, Some(1));
    for destination in [
        Destination::CreateQueue(name("Excess")),
        Destination::Append(temp),
    ] {
        assert!(
            state
                .action_step(
                    &db,
                    OWNER,
                    Request::Admit {
                        capture,
                        destination
                    }
                )
                .is_err()
        );
        assert!(state.action.is_none() && state.draft.is_none());
    }
    selection(
        &mut state,
        &db,
        selection::Request::CapturePage {
            token: capture,
            after: None,
        },
    );
    assert_eq!(db.queue_catalog().unwrap().len(), MAX_QUEUE_ROWS);
}

#[test]
fn action_failed_stage_and_publish_preserve_cursors_head_and_readback() {
    let (_sandbox, db, mut state) = fixture("action-transaction-fault", 4);
    let base = playlist(&db, &[4]);
    let scope = open(&mut state, &db, songs(Direction::Ascending));
    let capture = checked(&mut state, &db, scope, &[1, 2, 3]);
    let token = admit(&mut state, &db, capture, Destination::Append(base));
    state
        .action_step(&db, OWNER, Request::Continue(token))
        .unwrap(); // destination
    db.action_test_connection().execute_batch("CREATE TEMP TRIGGER action_stage_failure BEFORE INSERT ON collection_members WHEN new.track_id=3 BEGIN SELECT RAISE(ABORT,'generated action stage failure'); END").unwrap();
    assert!(
        state
            .action_step(&db, OWNER, Request::Continue(token))
            .is_err()
    );
    assert_eq!(state.action.as_ref().unwrap().after, None);
    assert_eq!(state.action.as_ref().unwrap().phase, Phase::Capture);
    let staged: i64 = db
        .action_test_connection()
        .query_row(
            "SELECT physical_count FROM collection_generations WHERE id=?1",
            [token.0.draft.0.get()],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(staged, 1); // chunk fully rolled back
    db.action_test_connection()
        .execute_batch("DROP TRIGGER temp.action_stage_failure")
        .unwrap();
    prepare(&mut state, &db, token);
    db.action_test_connection().execute_batch("CREATE TEMP TRIGGER action_publish_failure BEFORE UPDATE OF head ON collections BEGIN SELECT RAISE(ABORT,'generated action publication failure'); END").unwrap();
    assert!(
        state
            .action_step(&db, OWNER, Request::Publish(token))
            .is_err()
    );
    assert_eq!(db.collection_summary(base.id).unwrap().stamp, base);
    db.action_test_connection()
        .execute_batch("DROP TRIGGER temp.action_publish_failure")
        .unwrap();
    assert!(
        state
            .action_step(&db, OWNER, Request::Publish(token))
            .is_err()
    );
    assert!(matches!(
        state
            .action_step(&db, OWNER, Request::Outcome(token))
            .unwrap(),
        Response::Outcome(SnapshotOutcome::Sealed)
    ));
    let stamp = published(&mut state, &db, token);
    assert_eq!(members(&db, stamp), [4, 1, 2, 3]);
    // Simulate a committed result whose reply was lost. Indexed readback wins;
    // another Publish cannot modify/replay this operation.
    state.action.as_mut().unwrap().uncertain = true;
    assert!(
        matches!(state.action_step(&db, OWNER, Request::Outcome(token)).unwrap(), Response::Outcome(SnapshotOutcome::Published(id)) if id==stamp.id)
    );
    assert!(
        state
            .action_step(&db, OWNER, Request::Publish(token))
            .is_err()
    );
    state
        .action_step(&db, OWNER, Request::Retire(token))
        .unwrap();
}

#[test]
fn action_cancel_at_each_preparation_boundary_and_restart_readback() {
    let (sandbox, db, mut state) = fixture("action-cancel-reopen", 260);
    let base = playlist(&db, &[260, 2]);
    let mut receipts = Vec::new();
    for steps in 0..=5 {
        let scope = open(&mut state, &db, songs(Direction::Ascending));
        let capture = checked(&mut state, &db, scope, &(1..=260).collect::<Vec<_>>());
        let token = admit(&mut state, &db, capture, Destination::Append(base));
        for _ in 0..steps {
            state
                .action_step(&db, OWNER, Request::Continue(token))
                .unwrap();
        }
        assert_eq!(db.collection_summary(base.id).unwrap().stamp, base);
        assert!(matches!(
            state
                .action_step(&db, OWNER, Request::Retire(token))
                .unwrap(),
            Response::Outcome(SnapshotOutcome::Retired(None))
        ));
        receipts.push(token.receipt());
        retire_scope(&mut state, &db, scope);
        reclaim(&db);
        // Retired draft remains bounded and is reclaimed independently.
        while db.cleanup_collection_chunk().unwrap().removed_members > 0 {}
    }
    let scope = open(&mut state, &db, songs(Direction::Ascending));
    let capture = open_capture(&mut state, &db, scope, Some(1));
    let token = admit(
        &mut state,
        &db,
        capture,
        Destination::CreatePlaylist(name("Restart")),
    );
    prepare(&mut state, &db, token);
    let stamp = published(&mut state, &db, token);
    let receipt = token.receipt();
    drop(state); // worker lifetime tokens/pins are not restart authority
    db.close().unwrap();
    let db = Database::open(sandbox.paths.clone()).unwrap();
    db.abandon_membership_draft().unwrap();
    db.abandon_selection_scratch().unwrap();
    assert_eq!(
        db.membership_snapshot_outcome(receipt).unwrap(),
        SnapshotOutcome::Published(stamp.id)
    );
    assert_eq!(members(&db, stamp), [1]);
    for receipt in receipts {
        assert!(matches!(
            db.membership_snapshot_outcome(receipt).unwrap(),
            SnapshotOutcome::NotRetained
        ));
    }
    reclaim(&db);
    db.validate_selection_scratch().unwrap();
}

#[test]
fn action_library_loss_after_seal_rejects_publication_and_preserves_old_head() {
    let (_sandbox, db, mut state) = fixture("action-source-loss", 3);
    let base = playlist(&db, &[3]);
    let scope = open(&mut state, &db, songs(Direction::Ascending));
    let capture = open_capture(&mut state, &db, scope, Some(1));
    let token = admit(&mut state, &db, capture, Destination::Append(base));
    prepare(&mut state, &db, token);
    db.action_test_connection()
        .execute("UPDATE tracks SET missing=1 WHERE id=1", [])
        .unwrap();
    db.action_test_connection()
        .execute("UPDATE library_state SET revision=revision+1", [])
        .unwrap();
    assert!(
        state
            .action_step(&db, OWNER, Request::Publish(token))
            .is_err()
    );
    state
        .action_step(&db, OWNER, Request::Retire(token))
        .unwrap();
    let current = db.collection_summary(base.id).unwrap().stamp;
    assert_eq!(current.generation, base.generation);
    assert_eq!(members(&db, current), [3]);
}

#[test]
fn action_empty_physical_pages_continue_and_destination_pin_retires_explicitly() {
    let (_sandbox, db, mut state) = fixture("action-physical-continuation", 300);
    for sql in [
        "SELECT track_id,ordinal FROM selection_rows WHERE set_id=1 AND ordinal>0 ORDER BY ordinal LIMIT 128",
        "SELECT track_id FROM collection_members WHERE generation=1 ORDER BY ordinal LIMIT 1",
    ] {
        let plan = db
            .action_test_connection()
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .unwrap()
            .query_map([], |r| r.get::<_, String>(3))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert!(plan.iter().any(|p| p.contains("SEARCH")), "{plan:?}");
        assert!(
            !plan
                .iter()
                .any(|p| p.contains("SCAN") || p.contains("TEMP B-TREE")),
            "{plan:?}"
        );
    }
    let mut base = playlist(&db, &[]);
    // Small fixtures use the actual Stage1 builder to avoid 270 point commits.
    let draft = db
        .begin_membership_snapshot(SnapshotDestination::Replace(base))
        .unwrap();
    for ids in (1..=270).collect::<Vec<_>>().chunks(128) {
        db.stage_membership_chunk(draft, &ids.iter().copied().map(track).collect::<Vec<_>>())
            .unwrap();
    }
    db.seal_membership_snapshot(draft).unwrap();
    base = db.publish_membership_snapshot(draft).unwrap();
    db.cleanup_collection_chunk().unwrap(); // the original empty head
    db.action_test_connection()
        .execute("UPDATE tracks SET missing=1 WHERE id<=256", [])
        .unwrap();
    db.action_test_connection()
        .execute("UPDATE library_state SET revision=revision+1", [])
        .unwrap();
    base = db.collection_summary(base.id).unwrap().stamp;
    let scope = open(&mut state, &db, songs(Direction::Ascending));
    let capture = open_capture(&mut state, &db, scope, Some(300));
    let token = admit(&mut state, &db, capture, Destination::Append(base));
    for expected in [127, 255] {
        assert!(matches!(
            state
                .action_step(&db, OWNER, Request::Continue(token))
                .unwrap(),
            Response::Progress {
                phase: Phase::Destination,
                inspected: 128
            }
        ));
        assert_eq!(state.action.as_ref().unwrap().after, Some(expected));
    }
    prepare(&mut state, &db, token);
    let stamp = published(&mut state, &db, token);
    assert_eq!(
        members(&db, stamp),
        (257..=270).chain([300]).collect::<Vec<_>>()
    );
    assert_eq!(db.cleanup_collection_chunk().unwrap().removed_members, 0); // action owns old destination
    state
        .action_step(&db, OWNER, Request::Retire(token))
        .unwrap();
    assert_eq!(db.cleanup_collection_chunk().unwrap().removed_members, 128);
    assert_eq!(db.cleanup_collection_chunk().unwrap().removed_members, 128);
    assert_eq!(db.cleanup_collection_chunk().unwrap().removed_members, 14);
}

#[test]
fn action_retirement_failure_retains_owners_until_successful_readback_and_cleanup() {
    let (_sandbox, db, mut state) = fixture("action-retirement-failure", 3);
    let base = playlist(&db, &[3, 2]);
    let scope = open(&mut state, &db, songs(Direction::Ascending));
    let capture = open_capture(&mut state, &db, scope, Some(1));
    let token = admit(&mut state, &db, capture, Destination::Append(base));
    prepare(&mut state, &db, token);
    let stamp = published(&mut state, &db, token);
    db.action_test_connection().execute_batch("CREATE TEMP TRIGGER action_retire_failure BEFORE UPDATE OF state ON selection_sets WHEN new.kind=1 AND new.state=3 BEGIN SELECT RAISE(ABORT,'generated action retirement failure'); END").unwrap();
    assert!(
        state
            .action_step(&db, OWNER, Request::Retire(token))
            .is_err()
    );
    assert!(state.action.is_some() && state.draft.is_some());
    assert_eq!(db.cleanup_collection_chunk().unwrap().removed_members, 0);
    assert!(
        matches!(state.action_step(&db,OWNER,Request::Outcome(token)).unwrap(),Response::Outcome(SnapshotOutcome::Published(id)) if id==stamp.id)
    );
    db.action_test_connection()
        .execute_batch("DROP TRIGGER temp.action_retire_failure")
        .unwrap();
    state
        .action_step(&db, OWNER, Request::Retire(token))
        .unwrap();
    assert_eq!(db.cleanup_collection_chunk().unwrap().removed_members, 2);
    assert_eq!(members(&db, stamp), [3, 2, 1]);
}

#[test]
fn action_pin_backpressure_preserves_menu_and_failed_discard_requires_restart() {
    let (sandbox, db, mut state) = fixture("action-pin-backpressure", 3);
    let base = playlist(&db, &[1]);
    let pins = (0..MAX_GENERATION_PINS)
        .map(|_| db.pin_collection_generation(base).unwrap())
        .collect::<Vec<_>>();
    let scope = open(&mut state, &db, songs(Direction::Ascending));
    let capture = open_capture(&mut state, &db, scope, Some(2));
    assert!(
        state
            .action_step(
                &db,
                OWNER,
                Request::Admit {
                    capture,
                    destination: Destination::CreatePlaylist(name("Pin full"))
                }
            )
            .is_err()
    );
    assert!(state.action.is_none() && state.draft.is_none());
    selection(
        &mut state,
        &db,
        selection::Request::CapturePage {
            token: capture,
            after: None,
        },
    );
    db.cleanup_collection_chunk().unwrap(); // discarded zero-row draft
    db.action_test_connection().execute_batch("CREATE TEMP TRIGGER action_discard_failure BEFORE UPDATE OF status ON collection_generations WHEN new.status=3 BEGIN SELECT RAISE(ABORT,'generated action discard failure'); END").unwrap();
    let result = state.action_step(
        &db,
        OWNER,
        Request::Admit {
            capture,
            destination: Destination::CreatePlaylist(name("Discard fails")),
        },
    );
    assert!(matches!(result, Err(LibraryError::RuntimeCleanup { .. })));
    assert!(state.action.is_none() && state.draft.is_none());
    assert_eq!(db.playlist_count().unwrap(), 1);
    for pin in pins {
        db.release_collection_generation(pin).unwrap();
    }
    drop(state);
    db.close().unwrap(); // fatal owner policy: restart, not another admission
    let db = Database::open(sandbox.paths.clone()).unwrap();
    assert_eq!(db.abandon_membership_draft().unwrap(), 1);
    db.abandon_selection_scratch().unwrap();
    reclaim(&db);
    db.cleanup_collection_chunk().unwrap();
    assert_eq!(db.playlist_count().unwrap(), 1);
    db.begin_membership_snapshot(SnapshotDestination::CreatePlaylist(name("After restart")))
        .unwrap();
}

#[test]
fn action_restart_retires_abandoned_prepared_work_without_visible_partial_create() {
    let (sandbox, db, mut state) = fixture("action-abandoned-prepared", 3);
    let scope = open(&mut state, &db, songs(Direction::Ascending));
    let capture = checked(&mut state, &db, scope, &[1, 2, 3]);
    let token = admit(
        &mut state,
        &db,
        capture,
        Destination::CreatePlaylist(name("Abandoned")),
    );
    prepare(&mut state, &db, token);
    assert_eq!(db.playlist_count().unwrap(), 0);
    drop(state);
    db.close().unwrap();
    let db = Database::open(sandbox.paths.clone()).unwrap();
    assert_eq!(db.abandon_membership_draft().unwrap(), 1);
    db.abandon_selection_scratch().unwrap();
    assert_eq!(
        db.membership_snapshot_outcome(token.receipt()).unwrap(),
        SnapshotOutcome::Retired(None)
    );
    assert_eq!(db.playlist_count().unwrap(), 0);
    reclaim(&db);
    assert_eq!(db.cleanup_collection_chunk().unwrap().removed_members, 3);
    assert_eq!(
        db.membership_snapshot_outcome(token.receipt()).unwrap(),
        SnapshotOutcome::NotRetained
    );
}

fn wait(mut predicate: impl FnMut() -> bool) {
    let start = std::time::Instant::now();
    while !predicate() {
        assert!(start.elapsed() < std::time::Duration::from_secs(15));
        std::thread::yield_now();
    }
}
fn worker_call(worker: &LibraryWorker, request: CRequest) -> Reply {
    worker
        .try_collection(90, request, Cancellation::default())
        .unwrap();
    let mut reply = None;
    wait(|| {
        reply = worker.poll_collection();
        reply.is_some()
    });
    reply.unwrap()
}
fn worker_capture(worker: &LibraryWorker) -> (selection::ScopeToken, selection::CaptureToken) {
    let scope = match worker_call(
        worker,
        CRequest::Selection(selection::Request::OpenScope {
            source: songs(Direction::Ascending),
            query_epoch: 1,
            display_epoch: 2,
        }),
    )
    .result()
    .unwrap()
    {
        CResponse::Selection(selection::Response::Scope { token, .. }) => *token,
        _ => panic!(),
    };
    let capture = match worker_call(
        worker,
        CRequest::Selection(selection::Request::OpenCapture {
            token: scope,
            kind: selection::CaptureKind::SingleRow(track(1)),
        }),
    )
    .result()
    .unwrap()
    {
        CResponse::Selection(selection::Response::Capture(token)) => *token,
        _ => panic!(),
    };
    (scope, capture)
}

#[test]
fn action_worker_cancel_before_admission_and_after_commit_completion_wins() {
    let (sandbox, db, state) = fixture("action-worker-cancel", 3);
    drop(state);
    db.close().unwrap();
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    let (scope, capture) = worker_capture(&worker);
    let cancellation = Cancellation::default();
    cancellation.cancel();
    worker
        .try_collection(
            91,
            CRequest::Action(Request::Admit {
                capture,
                destination: Destination::CreatePlaylist(name("Cancelled")),
            }),
            cancellation,
        )
        .unwrap();
    let mut reply = None;
    wait(|| {
        reply = worker.poll_collection();
        reply.is_some()
    });
    assert!(matches!(
        reply.unwrap().result(),
        Err(LibraryError::CollectionCancelled)
    ));
    let token = match worker_call(
        &worker,
        CRequest::Action(Request::Admit {
            capture,
            destination: Destination::CreatePlaylist(name("Completed")),
        }),
    )
    .result()
    .unwrap()
    {
        CResponse::Action(Response::Admitted(token)) => *token,
        _ => panic!(),
    };
    worker_call(
        &worker,
        CRequest::Selection(selection::Request::RetireScope(scope)),
    )
    .result()
    .unwrap();
    for _ in 0..2 {
        worker_call(&worker, CRequest::Action(Request::Continue(token)))
            .result()
            .unwrap();
    }
    let gate = &worker.control.collections.step_gate;
    let hold = gate.arm();
    let cancellation = Cancellation::default();
    worker
        .try_collection(
            92,
            CRequest::Action(Request::Publish(token)),
            cancellation.clone(),
        )
        .unwrap();
    wait(|| gate.reached.load(Ordering::Acquire)); // the actual commit completed
    cancellation.cancel();
    drop(hold);
    let mut reply = None;
    wait(|| {
        reply = worker.poll_collection();
        reply.is_some()
    });
    let stamp = match reply.unwrap().result().unwrap() {
        CResponse::Action(Response::Published(stamp)) => *stamp,
        _ => panic!(),
    };
    // Terminal fences remain serviceable with that same cancelled request flag.
    worker
        .try_collection(
            94,
            CRequest::Action(Request::Outcome(token)),
            cancellation.clone(),
        )
        .unwrap();
    let mut reply = None;
    wait(|| {
        reply = worker.poll_collection();
        reply.is_some()
    });
    assert!(
        matches!(reply.unwrap().result().unwrap(), CResponse::Action(Response::Outcome(SnapshotOutcome::Published(id))) if *id==stamp.id)
    );
    worker
        .try_collection(95, CRequest::Action(Request::Retire(token)), cancellation)
        .unwrap();
    let mut reply = None;
    wait(|| {
        reply = worker.poll_collection();
        reply.is_some()
    });
    assert!(
        matches!(reply.unwrap().result().unwrap(), CResponse::Action(Response::Outcome(SnapshotOutcome::Published(id))) if *id==stamp.id)
    );
    worker.shutdown().unwrap();
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    assert!(
        matches!(worker_call(&worker,CRequest::RecoverOutcome(token.receipt())).result().unwrap(),CResponse::Outcome(SnapshotOutcome::Published(id)) if *id==stamp.id)
    );
    assert!(
        worker_call(&worker, CRequest::Action(Request::Outcome(token)))
            .result()
            .is_err()
    );
    worker.shutdown().unwrap();
}

#[test]
fn action_reserved_proof_service_between_every_action_and_cleanup_phase() {
    use crate::worker::playback_authority;
    let (sandbox, db, state) = fixture("action-worker-fairness", 300);
    let base = playlist(&db, &[]);
    let draft = db
        .begin_membership_snapshot(SnapshotDestination::Replace(base))
        .unwrap();
    for ids in (1..=270).collect::<Vec<_>>().chunks(128) {
        db.stage_membership_chunk(draft, &ids.iter().copied().map(track).collect::<Vec<_>>())
            .unwrap();
    }
    db.seal_membership_snapshot(draft).unwrap();
    let base = db.publish_membership_snapshot(draft).unwrap();
    db.cleanup_collection_chunk().unwrap();
    drop(state);
    db.close().unwrap();
    let worker = LibraryWorker::start(sandbox.paths.clone()).unwrap();
    let path = sandbox.paths.root().join("generated.wav");
    crate::import::tests::tagged_wav(&path, "Generated");
    let source = crate::import_source::identify(&path).unwrap();
    let inspection = crate::decoder_provider::inspect(
        source.clone(),
        crate::decoder_core::Cancellation::default(),
    )
    .unwrap();
    let facts =
        crate::metadata::technical::Facts::from_symphonia(&source, inspection.technical().unwrap())
            .unwrap();
    let query = worker
        .select_query(Query::new("", Direction::Ascending).unwrap())
        .unwrap();
    for _ in 0..5 {
        wait(|| worker.try_count(&query).is_ok());
    }
    wait(|| worker.metrics().waiting_for_result);
    let (scope, capture) = worker_capture(&worker);
    let mut serviced = 0;
    let mut proof_step = |request: CRequest| {
        let gate = &worker.control.collections.step_gate;
        let hold = gate.arm();
        worker
            .try_collection(93, request, Cancellation::default())
            .unwrap();
        wait(|| gate.reached.load(Ordering::Acquire));
        let authority = worker.playback_authority();
        let before = authority.proof_queries();
        let (tx, rx) = mpsc::sync_channel(1);
        worker
            .control
            .proof
            .install_test_work(playback_authority::Work {
                track: track(1),
                facts: facts.clone(),
                reply: playback_authority::ProofReply::Check(tx),
            });
        drop(hold);
        assert!(matches!(
            rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap(),
            Err(LibraryError::InvalidSource)
        ));
        assert_eq!(authority.proof_queries(), before + 1);
        let mut reply = None;
        wait(|| {
            reply = worker.poll_collection();
            reply.is_some()
        });
        let reply = reply.unwrap();
        assert!(reply.result().is_ok());
        serviced += 1;
        reply
    };
    let token = match proof_step(CRequest::Action(Request::Admit {
        capture,
        destination: Destination::Append(base),
    }))
    .result()
    .unwrap()
    {
        CResponse::Action(Response::Admitted(token)) => *token,
        _ => panic!(),
    };
    worker_call(
        &worker,
        CRequest::Selection(selection::Request::RetireScope(scope)),
    )
    .result()
    .unwrap();
    for expected in [
        Phase::Destination,
        Phase::Destination,
        Phase::Capture,
        Phase::Seal,
        Phase::Prepared,
    ] {
        assert!(
            matches!(proof_step(CRequest::Action(Request::Continue(token))).result().unwrap(),CResponse::Action(Response::Progress {phase,..}) if *phase==expected)
        );
    }
    proof_step(CRequest::Action(Request::Prepared(token)));
    proof_step(CRequest::Action(Request::Publish(token)));
    proof_step(CRequest::Action(Request::Outcome(token)));
    proof_step(CRequest::Reclaim); // old head pinned by action: still yields
    proof_step(CRequest::Action(Request::Retire(token)));
    proof_step(CRequest::Reclaim); // real 128-row old-head cleanup
    proof_step(CRequest::Selection(selection::Request::Reclaim));
    assert_eq!(serviced, 13);
    worker.shutdown().unwrap();
}
