//! Generated isolated roots; no GUI/audio endpoint/private data.
#[path = "queue_navigation_shuffle.rs"]
mod queue_navigation_shuffle;
use super::*;
use crate::worker::collections::{Request as CRequest, Response as CResponse, actions};
use crate::{
    database::{Database, tests::seed},
    test_support::Sandbox,
};
const OWNER: u64 = 77;

#[test]
fn ui_continuity_single_capture_checks_stamp_and_scope_atomically_without_rejected_allocation() {
    let (_sandbox, db, mut state) = fixture("detail-delete-exact-capture", 3);
    let expected = playlist(&db, &[1, 2]);
    let scope = open(&mut state, &db, false);
    let sets = || db.action_test_connection().query_row("SELECT count(*) FROM playlist_sets", [], |r| r.get::<_, u64>(0)).unwrap();
    let initial = sets();
    let mut stale_revision = expected;
    stale_revision.revision += 1;
    let mut stale_library = expected;
    stale_library.library_revision += 1;
    let mut stale_head = expected;
    stale_head.generation = MembershipGeneration::new(expected.generation.get() + 1).unwrap();
    let mut wrong_kind = expected;
    wrong_kind.id = CollectionId::Queue(QueueId::new(expected.id.get()).unwrap());
    for stale in [stale_revision, stale_library, stale_head, wrong_kind] {
        let result = state.playlists.step(&db, OWNER, Request::OpenSingleCapture { token: scope, expected: stale });
        assert!(matches!(result, Err(LibraryError::Io(ref e)) if e.get_ref().and_then(|e| e.downcast_ref::<CollectionError>()) == Some(&CollectionError::Stale)));
        assert_eq!(sets(), initial, "Rejected capture allocated a scratch set");
    }
    assert!(state.playlists.step(&db, OWNER + 1, Request::OpenSingleCapture { token: scope, expected }).is_err());
    assert_eq!(sets(), initial);
    let Response::Capture(capture) = call(&mut state, &db, Request::OpenSingleCapture { token: scope, expected }) else { panic!() };
    assert_eq!(sets(), initial + 1);
    assert!(matches!(state.playlists.step(&db, OWNER, Request::OpenSingleCapture { token: scope, expected }), Err(LibraryError::Io(ref e)) if e.get_ref().and_then(|e| e.downcast_ref::<CollectionError>()) == Some(&CollectionError::Busy)));
    assert_eq!(sets(), initial + 1);
    let token = deletion(&mut state, &db, capture);
    // Mutation after admission must skip this exact captured generation.
    let changed = db.append_member(expected, track(3)).unwrap();
    call(&mut state, &db, Request::ContinueDelete(token));
    let result = outcome(&mut state, &db, token);
    assert!(result.complete);
    assert_eq!((result.deleted, result.skipped), (0, 1));
    assert_eq!(db.collection_summary(expected.id).unwrap().stamp, changed);
    call(&mut state, &db, Request::RetireDelete(token));
    call(&mut state, &db, Request::RetireScope(scope));
    let before = sets();
    assert!(state.playlists.step(&db, OWNER, Request::OpenSingleCapture { token: scope, expected: changed }).is_err());
    assert_eq!(sets(), before);
    clean(&db);
    db.validate_playlist_scratch().unwrap();
}
fn track(v: i64) -> TrackId {
    TrackId::new(v).unwrap()
}

#[test]
fn playlist_storage_ordered_feed_measurement() {
    for shuffled in [false,true] {
        let (_sandbox, db, mut state) = fixture("playlist-storage-feed",260);
        let p = playlist(&db,&(1..=260).collect::<Vec<_>>());
        let scope = open(&mut state,&db,false);
        let cap = checked(&mut state,&db,scope,&[p]);
        db.playlist_admit(cap.id,42).unwrap();
        loop { if db.playlist_union_step(cap.id).unwrap().1 { break; } }
        if shuffled { loop { if db.playlist_shuffle_step(cap.id).unwrap().1 { break; } } }
        let draft = db.begin_membership_snapshot(SnapshotDestination::CreatePlaylist(name("Measured feed"))).unwrap();
        for chunk in 0..3 {
            let (result,calls,bytes) = crate::performance_support::allocations(|| db.playlist_feed_step(cap.id,draft,shuffled));
            let (inspected,done) = result.unwrap();
            assert_eq!(inspected,if chunk<2 {128} else {4});
            assert_eq!(done,chunk==2);
            println!("playlist_storage feed shuffled={shuffled} chunk={chunk} rows={inspected} rust_calls={calls} rust_requested_bytes={bytes}");
        }
        db.seal_membership_snapshot(draft).unwrap();
        let result = db.publish_membership_snapshot(draft).unwrap();
        let mut actual = members(&db,result);
        if shuffled {actual.sort_unstable();}
        assert_eq!(actual,(1..=260).collect::<Vec<_>>());
        db.playlist_retire(cap.id).unwrap();
        db.playlist_retire(scope.id).unwrap();
        clean(&db);
        db.close().unwrap();
    }
}

#[test]
fn playlist_storage_feed_continuation_failure_rolls_back_members_and_receipt() {
    for shuffled in [false,true] {
        let (_sandbox, db, mut state) = fixture("playlist-storage-feed-rollback",130);
        let p = playlist(&db,&(1..=130).collect::<Vec<_>>());
        let scope = open(&mut state,&db,false);
        let cap = checked(&mut state,&db,scope,&[p]);
        db.playlist_admit(cap.id,123).unwrap();
        loop { if db.playlist_union_step(cap.id).unwrap().1 {break;} }
        if shuffled {loop {if db.playlist_shuffle_step(cap.id).unwrap().1 {break;}}}
        let draft = db.begin_membership_snapshot(SnapshotDestination::CreatePlaylist(name("Atomic continuation"))).unwrap();
        db.action_test_connection().execute_batch("CREATE TEMP TRIGGER feed_continuation_failure BEFORE UPDATE OF feed_after ON playlist_sets BEGIN SELECT RAISE(ABORT,'generated continuation failure'); END").unwrap();
        assert!(db.playlist_feed_step(cap.id,draft,shuffled).is_err());
        let receipt:(i64,i64,i64,i64) = db.action_test_connection().query_row("SELECT physical_count,next_ordinal,live_count,(SELECT count(*) FROM collection_members WHERE generation=?1) FROM collection_generations WHERE id=?1",[draft.0.get()],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).unwrap();
        assert_eq!(receipt,(0,0,0,0));
        let continuation:(i64,Vec<u8>) = db.action_test_connection().query_row("SELECT feed_after,feed_key FROM playlist_sets WHERE id=?1",[cap.id],|r|Ok((r.get(0)?,r.get(1)?))).unwrap();
        assert_eq!(continuation,(-1,Vec::new()));
        db.action_test_connection().execute_batch("DROP TRIGGER temp.feed_continuation_failure").unwrap();
        assert_eq!(db.playlist_feed_step(cap.id,draft,shuffled).unwrap(),(128,false));
        assert_eq!(db.playlist_feed_step(cap.id,draft,shuffled).unwrap(),(2,true));
        assert_eq!(db.playlist_feed_step(cap.id,draft,shuffled).unwrap(),(0,true));
        db.seal_membership_snapshot(draft).unwrap();
        let published = db.publish_membership_snapshot(draft).unwrap();
        let mut actual = members(&db,published);
        if shuffled {actual.sort_unstable();}
        assert_eq!(actual,(1..=130).collect::<Vec<_>>());
        db.playlist_retire(cap.id).unwrap();
        db.playlist_retire(scope.id).unwrap();
        clean(&db);
        db.close().unwrap();
    }
}
fn name(v: &str) -> CollectionName {
    CollectionName::new(v).unwrap()
}
fn fixture(label: &str, rows: usize) -> (Sandbox, Database, super::super::State) {
    let s = Sandbox::new(label);
    let db = Database::open(s.paths.clone()).unwrap();
    seed(&db, rows).unwrap();
    (s, db, super::super::State::default())
}
fn playlist(db: &Database, ids: &[i64]) -> CollectionStamp {
    let mut p = db.create_playlist(name("Generated")).unwrap();
    if ids.len() <= 3 {
        for &id in ids {
            p = db.append_member(p, track(id)).unwrap();
        }
        return p;
    }
    let d = db
        .begin_membership_snapshot(SnapshotDestination::Replace(p))
        .unwrap();
    for chunk in ids.chunks(128) {
        db.stage_membership_chunk(d, &chunk.iter().copied().map(track).collect::<Vec<_>>())
            .unwrap();
    }
    db.seal_membership_snapshot(d).unwrap();
    p = db.publish_membership_snapshot(d).unwrap();
    db.cleanup_collection_chunk().unwrap();
    p
}
fn pid(p: CollectionStamp) -> PlaylistId {
    match p.id {
        CollectionId::Playlist(p) => p,
        _ => panic!(),
    }
}
fn call(st: &mut super::super::State, db: &Database, r: Request) -> Response {
    st.playlists.step(db, OWNER, r).unwrap()
}
fn open(st: &mut super::super::State, db: &Database, descending: bool) -> ScopeToken {
    match call(
        st,
        db,
        Request::OpenScope {
            catalog_revision: db.collection_state().unwrap().catalog_revision,
            query_epoch: 12,
            display_epoch: 34,
            descending,
        },
    ) {
        Response::Scope(t) => t,
        _ => panic!(),
    }
}
fn capture(
    st: &mut super::super::State,
    db: &Database,
    t: ScopeToken,
    kind: CaptureKind,
) -> CaptureToken {
    match call(st, db, Request::OpenCapture { token: t, kind }) {
        Response::Capture(t) => t,
        _ => panic!(),
    }
}
fn build(st: &mut super::super::State, db: &Database, c: CaptureToken) {
    for _ in 0..1000 {
        match call(st, db, Request::BuildCapture(c)) {
            Response::Progress {
                inspected,
                complete,
                ..
            } => {
                assert!(inspected <= 128);
                if complete {
                    return;
                }
            }
            _ => panic!(),
        }
    }
    panic!()
}
fn checked(
    st: &mut super::super::State,
    db: &Database,
    t: ScopeToken,
    ps: &[CollectionStamp],
) -> CaptureToken {
    for &p in ps {
        call(
            st,
            db,
            Request::Click {
                token: t,
                playlist: pid(p),
                checked: true,
            },
        );
    }
    let c = capture(st, db, t, CaptureKind::Checked);
    build(st, db, c);
    c
}
fn admit(
    st: &mut super::super::State,
    db: &Database,
    c: CaptureToken,
    destination: actions::Destination,
    order: PlaylistOrder,
) -> actions::ActionToken {
    match st
        .action_step(
            db,
            OWNER,
            actions::Request::AdmitPlaylists {
                capture: c,
                destination,
                order,
            },
        )
        .unwrap()
    {
        actions::Response::Admitted(t) => t,
        _ => panic!(),
    }
}
fn prepare(st: &mut super::super::State, db: &Database, t: actions::ActionToken) {
    for _ in 0..10000 {
        match st
            .action_step(db, OWNER, actions::Request::Continue(t))
            .unwrap()
        {
            actions::Response::Progress { phase, inspected } => {
                assert!(inspected <= 128);
                if phase == actions::Phase::Prepared {
                    return;
                }
            }
            _ => panic!(),
        }
    }
    panic!()
}
fn publish(
    st: &mut super::super::State,
    db: &Database,
    t: actions::ActionToken,
) -> CollectionStamp {
    match st
        .action_step(db, OWNER, actions::Request::Publish(t))
        .unwrap()
    {
        actions::Response::Published(s) => s,
        _ => panic!(),
    }
}
fn members(db: &Database, p: CollectionStamp) -> Vec<i64> {
    let mut after = None;
    let mut ids = Vec::new();
    loop {
        let page = db.membership_page(p, after).unwrap();
        ids.extend(page.rows.iter().map(|r| r.track.get()));
        after = page.next_after;
        if after.is_none() {
            return ids;
        }
    }
}
fn retire(st: &mut super::super::State, db: &Database, t: actions::ActionToken) {
    st.action_step(db, OWNER, actions::Request::Retire(t))
        .unwrap();
}
fn clean(db: &Database) {
    for _ in 0..10000 {
        let (removed, pending) = db.cleanup_playlist_chunk(None).unwrap();
        assert!(removed <= 128);
        if !pending {
            return;
        }
    }
    panic!()
}
fn deletion(st: &mut super::super::State, db: &Database, c: CaptureToken) -> DeleteToken {
    match call(st, db, Request::BeginDelete(c)) {
        Response::Deleting(t) => t,
        _ => panic!(),
    }
}
fn outcome(st: &mut super::super::State, db: &Database, t: DeleteToken) -> DeleteOutcome {
    match call(st, db, Request::DeleteOutcome(t)) {
        Response::Deleted(o) => o,
        _ => panic!(),
    }
}
#[test]
fn noncontiguous_catalog_freeze_display_order_and_single_row() {
    let (_s, db, mut st) = fixture("playlist-order", 6);
    let a = playlist(&db, &[3, 1]);
    let gap = playlist(&db, &[6]);
    let b = playlist(&db, &[1, 2]);
    let c = playlist(&db, &[5, 3]);
    let scope = open(&mut st, &db, true);
    assert_eq!((scope.query_epoch, scope.display_epoch), (12, 34));
    for p in [a, b, c] {
        call(
            &mut st,
            &db,
            Request::Click {
                token: scope,
                playlist: pid(p),
                checked: true,
            },
        );
    }
    let cap = capture(&mut st, &db, scope, CaptureKind::Checked);
    call(
        &mut st,
        &db,
        Request::Click {
            token: scope,
            playlist: pid(c),
            checked: false,
        },
    );
    call(
        &mut st,
        &db,
        Request::Click {
            token: scope,
            playlist: pid(gap),
            checked: true,
        },
    );
    build(&mut st, &db, cap);
    let token = admit(
        &mut st,
        &db,
        cap,
        actions::Destination::CreateQueue(name("Union")),
        PlaylistOrder::Stored,
    );
    // Menu scope can be retired/reclaimed without revoking admitted references.
    call(&mut st, &db, Request::RetireScope(scope));
    clean(&db);
    prepare(&mut st, &db, token);
    let p = publish(&mut st, &db, token);
    assert_eq!(members(&db, p), [5, 3, 1, 2]);
    retire(&mut st, &db, token);
    clean(&db);
    let scope = open(&mut st, &db, false);
    let _ = checked(&mut st, &db, scope, &[a, b]);
    let old = st.playlists.capture.unwrap();
    call(&mut st, &db, Request::RetireCapture(old));
    clean(&db);
    let cap = capture(&mut st, &db, scope, CaptureKind::SingleRow(pid(c)));
    let token = admit(
        &mut st,
        &db,
        cap,
        actions::Destination::CreateQueue(name("Row")),
        PlaylistOrder::Stored,
    );
    prepare(&mut st, &db, token);
    let p = publish(&mut st, &db, token);
    assert_eq!(members(&db, p), [5, 3]);
    retire(&mut st, &db, token);
}
#[test]
fn many_playlist_references_exceed_rust_pin_cap_and_reclaim_boundedly() {
    let (_s, db, mut st) = fixture("playlist-many", 1);
    let mut ps = Vec::new();
    for _ in 0..140 {
        ps.push(playlist(&db, &[1]));
    }
    let scope = open(&mut st, &db, true);
    let cap = checked(&mut st, &db, scope, &ps);
    let refs: i64 = db
        .action_test_connection()
        .query_row(
            "SELECT count(*) FROM playlist_rows WHERE set_id=?1 AND generation IS NOT NULL",
            [cap.id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(refs, 140);
    let token = admit(
        &mut st,
        &db,
        cap,
        actions::Destination::CreateQueue(name("Many")),
        PlaylistOrder::Stored,
    );
    prepare(&mut st, &db, token);
    let p = publish(&mut st, &db, token);
    assert_eq!(members(&db, p), [1]);
    // Captured generation stays retained after catalog deletion until SQL refs clean.
    db.delete_collection(ps[0], db.collection_state().unwrap())
        .unwrap();
    assert!(!db.cleanup_collection_chunk().unwrap().removed_generation);
    retire(&mut st, &db, token);
    clean(&db);
    assert!(db.cleanup_collection_chunk().unwrap().removed_generation);
    db.validate_playlist_scratch().unwrap();
}
#[test]
fn empty_and_large_union_keep_physical_continuation_and_first_occurrence() {
    let (_s, db, mut st) = fixture("playlist-large", 600);
    let a = playlist(&db, &(1..=400).collect::<Vec<_>>());
    let b = playlist(&db, &(200..=600).rev().collect::<Vec<_>>());
    let empty = playlist(&db, &[]);
    db.action_test_connection()
        .execute("UPDATE tracks SET missing=1 WHERE id<=256", [])
        .unwrap();
    db.action_test_connection()
        .execute("UPDATE library_state SET revision=revision+1", [])
        .unwrap();
    let scope = open(&mut st, &db, false);
    let cap = checked(&mut st, &db, scope, &[a, b, empty]);
    let token = admit(
        &mut st,
        &db,
        cap,
        actions::Destination::CreateQueue(name("Large")),
        PlaylistOrder::Stored,
    );
    for _ in 0..2 {
        assert!(matches!(
            st.action_step(&db, OWNER, actions::Request::Continue(token))
                .unwrap(),
            actions::Response::Progress {
                phase: actions::Phase::Union,
                inspected: 128
            }
        ));
    }
    let count: i64 = db
        .action_test_connection()
        .query_row(
            "SELECT union_count FROM playlist_sets WHERE id=?1",
            [cap.id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(count, 0);
    prepare(&mut st, &db, token);
    let p = publish(&mut st, &db, token);
    assert_eq!(
        members(&db, p),
        (257..=400).chain((401..=600).rev()).collect::<Vec<_>>()
    );
    retire(&mut st, &db, token);
    call(&mut st, &db, Request::RetireScope(scope));
    clean(&db);
    let scope = open(&mut st, &db, false);
    let cap = checked(&mut st, &db, scope, &[empty]);
    let token = admit(
        &mut st,
        &db,
        cap,
        actions::Destination::CreateQueue(name("Empty")),
        PlaylistOrder::Shuffle { seed: 0 },
    );
    prepare(&mut st, &db, token);
    assert!(matches!(
        st.action_step(&db, OWNER, actions::Request::Prepared(token))
            .unwrap(),
        actions::Response::Prepared(actions::PreparedAction {
            first: None,
            count: 0,
            ..
        })
    ));
    retire(&mut st, &db, token);
}
fn shuffle_result(seed: u64) -> Vec<i64> {
    let (_s, db, mut st) = fixture("playlist-shuffle", 300);
    let a = playlist(&db, &(1..=200).collect::<Vec<_>>());
    let b = playlist(&db, &(100..=300).rev().collect::<Vec<_>>());
    let scope = open(&mut st, &db, false);
    let cap = checked(&mut st, &db, scope, &[a, b]);
    let token = admit(
        &mut st,
        &db,
        cap,
        actions::Destination::CreateQueue(name("Shuffled")),
        PlaylistOrder::Shuffle { seed },
    );
    prepare(&mut st, &db, token);
    let p = publish(&mut st, &db, token);
    let ids = members(&db, p);
    assert_eq!(members(&db, p), ids);
    retire(&mut st, &db, token);
    ids
}
#[test]
fn deterministic_one_global_shuffle_after_dedup_across_chunks() {
    let a = shuffle_result(123);
    assert_eq!(a, shuffle_result(123));
    assert_ne!(a, shuffle_result(124));
    let mut sorted = a.clone();
    sorted.sort_unstable();
    assert_eq!(sorted, (1..=300).collect::<Vec<_>>());
    assert!(a[..20].iter().any(|id| *id <= 100) && a[..20].iter().any(|id| *id > 200));
}
#[test]
fn shuffle_rollback_rng_and_feed_cursor_are_transactional_and_ties_stable() {
    let (_s, db, mut st) = fixture("playlist-shuffle-fault", 270);
    let p = playlist(&db, &(1..=270).rev().collect::<Vec<_>>());
    let scope = open(&mut st, &db, false);
    let cap = checked(&mut st, &db, scope, &[p]);
    let token = admit(
        &mut st,
        &db,
        cap,
        actions::Destination::CreateQueue(name("Tie")),
        PlaylistOrder::Shuffle { seed: 42 },
    );
    loop {
        if matches!(
            st.action_step(&db, OWNER, actions::Request::Continue(token))
                .unwrap(),
            actions::Response::Progress {
                phase: actions::Phase::Shuffle,
                ..
            }
        ) {
            break;
        }
    }
    let before: (i64, Vec<u8>) = db
        .action_test_connection()
        .query_row(
            "SELECT shuffle_after,rng FROM playlist_sets WHERE id=?1",
            [cap.id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    db.action_test_connection().execute_batch("CREATE TEMP TRIGGER shuffle_failure BEFORE UPDATE OF random_key ON playlist_order WHEN old.ordinal=20 BEGIN SELECT RAISE(ABORT,'generated shuffle failure'); END").unwrap();
    assert!(
        st.action_step(&db, OWNER, actions::Request::Continue(token))
            .is_err()
    );
    let after: (i64, Vec<u8>) = db
        .action_test_connection()
        .query_row(
            "SELECT shuffle_after,rng FROM playlist_sets WHERE id=?1",
            [cap.id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(before, after);
    let assigned: i64 = db
        .action_test_connection()
        .query_row(
            "SELECT count(*) FROM playlist_order WHERE length(random_key)=16",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(assigned, 0);
    db.action_test_connection()
        .execute_batch("DROP TRIGGER temp.shuffle_failure")
        .unwrap();
    loop {
        if matches!(
            st.action_step(&db, OWNER, actions::Request::Continue(token))
                .unwrap(),
            actions::Response::Progress {
                phase: actions::Phase::OrderedCapture,
                ..
            }
        ) {
            break;
        }
    }
    // Deliberate collision exercises SQL key/ordinal policy across three batches.
    db.action_test_connection()
        .execute(
            "UPDATE playlist_order SET random_key=zeroblob(16) WHERE set_id=?1",
            [cap.id],
        )
        .unwrap();
    db.action_test_connection().execute_batch("CREATE TEMP TRIGGER feed_failure BEFORE INSERT ON collection_members WHEN new.track_id=250 BEGIN SELECT RAISE(ABORT,'generated feed failure'); END").unwrap();
    assert!(
        st.action_step(&db, OWNER, actions::Request::Continue(token))
            .is_err()
    );
    let after: i64 = db
        .action_test_connection()
        .query_row(
            "SELECT feed_after FROM playlist_sets WHERE id=?1",
            [cap.id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(after, -1);
    db.action_test_connection()
        .execute_batch("DROP TRIGGER temp.feed_failure")
        .unwrap();
    prepare(&mut st, &db, token);
    let p = publish(&mut st, &db, token);
    assert_eq!(members(&db, p), (1..=270).rev().collect::<Vec<_>>());
    retire(&mut st, &db, token);
}
#[test]
fn catalog_stale_epoch_owner_and_incomplete_admission_preserve_capture() {
    let (_s, db, mut st) = fixture("playlist-stale", 2);
    let p = playlist(&db, &[1]);
    let scope = open(&mut st, &db, false);
    let mut wrong = scope;
    wrong.display_epoch += 1;
    assert!(
        st.playlists
            .step(
                &db,
                OWNER,
                Request::Click {
                    token: wrong,
                    playlist: pid(p),
                    checked: true
                }
            )
            .is_err()
    );
    call(
        &mut st,
        &db,
        Request::Click {
            token: scope,
            playlist: pid(p),
            checked: true,
        },
    );
    let cap = capture(&mut st, &db, scope, CaptureKind::Checked);
    assert!(
        st.action_step(
            &db,
            OWNER,
            actions::Request::AdmitPlaylists {
                capture: cap,
                destination: actions::Destination::Temporary,
                order: PlaylistOrder::Stored
            }
        )
        .is_err()
    );
    assert_eq!(st.playlists.capture, Some(cap));
    build(&mut st, &db, cap);
    assert!(
        st.action_step(
            &db,
            OWNER + 1,
            actions::Request::AdmitPlaylists {
                capture: cap,
                destination: actions::Destination::Temporary,
                order: PlaylistOrder::Stored
            }
        )
        .is_err()
    );
    db.rename_collection(p, name("Renamed")).unwrap();
    assert!(
        st.action_step(
            &db,
            OWNER,
            actions::Request::AdmitPlaylists {
                capture: cap,
                destination: actions::Destination::Temporary,
                order: PlaylistOrder::Stored
            }
        )
        .is_err()
    );
    assert_eq!(st.playlists.capture, Some(cap));
    call(&mut st, &db, Request::RetireScope(scope));
    clean(&db);
}
#[test]
fn source_rename_content_delete_and_library_loss_reject_before_publication() {
    for mode in 0..4 {
        let (_s, db, mut st) = fixture("playlist-source-change", 2);
        let p = playlist(&db, &[1]);
        let scope = open(&mut st, &db, false);
        let cap = checked(&mut st, &db, scope, &[p]);
        let token = admit(
            &mut st,
            &db,
            cap,
            actions::Destination::CreateQueue(name("Never")),
            PlaylistOrder::Stored,
        );
        prepare(&mut st, &db, token);
        match mode {
            0 => db.rename_collection(p, name("Changed")).unwrap(),
            1 => {
                db.append_member(p, track(2)).unwrap();
            }
            2 => {
                db.delete_collection(p, db.collection_state().unwrap())
                    .unwrap();
            }
            _ => {
                db.action_test_connection()
                    .execute("UPDATE library_state SET revision=revision+1", [])
                    .unwrap();
            }
        }
        assert!(
            st.action_step(&db, OWNER, actions::Request::Prepared(token))
                .is_err()
        );
        assert!(
            st.action_step(&db, OWNER, actions::Request::Publish(token))
                .is_err()
        );
        retire(&mut st, &db, token);
        assert_eq!(db.queue_catalog().unwrap().len(), 0);
    }
}
#[test]
fn append_global_dedup_queue_limit_and_temporary_guard() {
    let (_s, db, mut st) = fixture("playlist-destination", 4);
    let p = playlist(&db, &[3, 1, 2]);
    let q = db.create_user_queue(name("Base")).unwrap();
    let q = db.append_member(q, track(2)).unwrap();
    let scope = open(&mut st, &db, false);
    let cap = checked(&mut st, &db, scope, &[p]);
    let token = admit(
        &mut st,
        &db,
        cap,
        actions::Destination::Append(q),
        PlaylistOrder::Stored,
    );
    prepare(&mut st, &db, token);
    let q = publish(&mut st, &db, token);
    assert_eq!(members(&db, q), [2, 3, 1]);
    retire(&mut st, &db, token);
    call(&mut st, &db, Request::RetireScope(scope));
    clean(&db);
    db.cleanup_collection_chunk().unwrap();
    for _ in 1..16 {
        db.create_user_queue(name("Limit")).unwrap();
    }
    let scope = open(&mut st, &db, false);
    let cap = checked(&mut st, &db, scope, &[p]);
    assert!(
        st.action_step(
            &db,
            OWNER,
            actions::Request::AdmitPlaylists {
                capture: cap,
                destination: actions::Destination::CreateQueue(name("Over")),
                order: PlaylistOrder::Stored
            }
        )
        .is_err()
    );
    assert_eq!(st.playlists.capture, Some(cap));
    let token = admit(
        &mut st,
        &db,
        cap,
        actions::Destination::Temporary,
        PlaylistOrder::Shuffle { seed: 1 },
    );
    prepare(&mut st, &db, token);
    assert!(
        st.action_step(&db, OWNER, actions::Request::Publish(token))
            .is_err()
    );
    assert_eq!(db.collection_state().unwrap().selected_queue, None);
    retire(&mut st, &db, token);
}
#[test]
fn selected_delete_partial_cancel_stale_skip_and_independent_queue_preservation() {
    let (_s, db, mut st) = fixture("playlist-delete", 3);
    let a = playlist(&db, &[1, 2]);
    let b = playlist(&db, &[2]);
    let c = playlist(&db, &[3]);
    let q = db.create_user_queue(name("Independent")).unwrap();
    let q = db.append_member(q, track(1)).unwrap();
    let scope = open(&mut st, &db, false);
    let cap = checked(&mut st, &db, scope, &[a, b, c]);
    let token = deletion(&mut st, &db, cap);
    // A stale captured playlist is explicitly skipped, without deleting newer data.
    db.rename_collection(b, name("Changed after admission"))
        .unwrap();
    call(&mut st, &db, Request::ContinueDelete(token));
    let o = outcome(&mut st, &db, token);
    assert_eq!((o.deleted, o.skipped, o.complete), (1, 0, false));
    call(&mut st, &db, Request::ContinueDelete(token));
    let o = outcome(&mut st, &db, token);
    assert_eq!((o.deleted, o.skipped), (1, 1));
    call(&mut st, &db, Request::CancelDelete(token));
    let o = outcome(&mut st, &db, token);
    assert!(o.complete && o.cancelled);
    assert_eq!(o.deleted, 1);
    assert!(db.collection_summary(c.id).is_ok());
    assert!(db.collection_summary(b.id).is_ok());
    assert_eq!(members(&db, q), [1]);
    assert_eq!(
        db.count(&crate::query::Query::new("", crate::query::Direction::Ascending).unwrap())
            .unwrap(),
        3
    );
    call(&mut st, &db, Request::RetireDelete(token));
    call(&mut st, &db, Request::RetireScope(scope));
    clean(&db);
    db.validate_playlist_scratch().unwrap();
}
#[test]
fn delete_backpressure_fault_uncertainty_reopen_and_explicit_cleanup() {
    let (s, db, mut st) = fixture("playlist-delete-reopen", 1);
    let mut ps = Vec::new();
    for _ in 0..12 {
        ps.push(playlist(&db, &[1]));
    }
    let scope = open(&mut st, &db, false);
    let cap = checked(&mut st, &db, scope, &ps);
    let token = deletion(&mut st, &db, cap);
    db.action_test_connection().execute_batch("CREATE TEMP TRIGGER delete_failure BEFORE UPDATE OF deleted ON playlist_sets BEGIN SELECT RAISE(ABORT,'generated delete failure'); END").unwrap();
    assert!(
        st.playlists
            .step(&db, OWNER, Request::ContinueDelete(token))
            .is_err()
    );
    assert!(db.collection_summary(ps[0].id).is_ok());
    db.action_test_connection()
        .execute_batch("DROP TRIGGER temp.delete_failure")
        .unwrap();
    assert!(
        st.playlists
            .step(&db, OWNER, Request::ContinueDelete(token))
            .is_err()
    );
    assert_eq!(outcome(&mut st, &db, token).deleted, 0);
    for _ in 0..8 {
        call(&mut st, &db, Request::ContinueDelete(token));
    }
    assert!(
        st.playlists
            .step(&db, OWNER, Request::ContinueDelete(token))
            .is_err()
    );
    assert_eq!(outcome(&mut st, &db, token).deleted, 8);
    db.cleanup_collection_chunk().unwrap();
    call(&mut st, &db, Request::ContinueDelete(token));
    let receipt = token.receipt();
    assert_eq!(outcome(&mut st, &db, token).deleted, 9);
    drop(st);
    db.close().unwrap();
    let db = Database::open(s.paths.clone()).unwrap();
    db.abandon_playlist_scratch().unwrap();
    let o = db.playlist_delete_outcome(receipt).unwrap().unwrap();
    assert_eq!(o.deleted, 9);
    assert!(o.complete && o.cancelled);
    assert!(db.collection_summary(ps[9].id).is_ok());
    db.playlist_retire(receipt.get()).unwrap();
    clean(&db);
    for _ in 0..20 {
        db.cleanup_collection_chunk().unwrap();
    }
    db.validate_playlist_scratch().unwrap();
    db.validate_playlist_scratch().unwrap();
    assert!(db.playlist_delete_outcome(receipt).unwrap().is_none());
}
#[test]
fn persisted_membership_receipt_roundtrip_wrong_installation_and_malformed() {
    let (s, db, mut st) = fixture("receipt-roundtrip-曲", 1);
    let p = playlist(&db, &[1]);
    let scope = open(&mut st, &db, false);
    let cap = checked(&mut st, &db, scope, &[p]);
    let token = admit(
        &mut st,
        &db,
        cap,
        actions::Destination::CreateQueue(name("Persisted")),
        PlaylistOrder::Stored,
    );
    prepare(&mut st, &db, token);
    let bytes = token.receipt().encode_recovery(&s.paths).unwrap();
    let path = s.paths.data_dir().join("receipt.bin");
    std::fs::write(&path, &bytes).unwrap();
    let p = publish(&mut st, &db, token);
    drop(st);
    db.close().unwrap();
    let bytes = std::fs::read(path).unwrap();
    let receipt = MembershipDraft::decode_recovery(&bytes, &s.paths).unwrap();
    let db = Database::open(s.paths.clone()).unwrap();
    assert_eq!(
        db.membership_snapshot_outcome(receipt).unwrap(),
        SnapshotOutcome::Published(p.id)
    );
    let other = Sandbox::new("receipt-other");
    assert!(MembershipDraft::decode_recovery(&bytes, &other.paths).is_err());
    for edit in 0..8 {
        let mut bad = bytes.clone();
        match edit {
            0 => bad[4] = 2,
            1 => bad[5] = 0,
            2 => bad[6..14].fill(0),
            3 => bad[6..14].fill(255),
            4 => {
                bad.pop();
            }
            5 => bad.push(0),
            6 => bad[14..18].fill(255),
            _ => bad[18] ^= 1,
        }
        assert!(MembershipDraft::decode_recovery(&bad, &s.paths).is_err());
    }
    for len in 0..18 {
        assert!(MembershipDraft::decode_recovery(&bytes[..len], &s.paths).is_err());
    }
}
#[test]
fn scratch_owner_admission_restart_and_schema_refusal_preserve_bytes() {
    let (s, db, mut st) = fixture("playlist-scratch", 1);
    let p = playlist(&db, &[1]);
    let scope = open(&mut st, &db, false);
    for _ in 0..3 {
        let c = capture(&mut st, &db, scope, CaptureKind::SingleRow(pid(p)));
        call(&mut st, &db, Request::RetireCapture(c));
    }
    assert!(
        st.playlists
            .step(
                &db,
                OWNER,
                Request::OpenCapture {
                    token: scope,
                    kind: CaptureKind::SingleRow(pid(p))
                }
            )
            .is_err()
    );
    clean(&db);
    let c = capture(&mut st, &db, scope, CaptureKind::SingleRow(pid(p)));
    let token = admit(
        &mut st,
        &db,
        c,
        actions::Destination::CreateQueue(name("Abandon")),
        PlaylistOrder::Shuffle { seed: 2 },
    );
    let receipt = token.receipt();
    drop(st);
    db.close().unwrap();
    let db = Database::open(s.paths.clone()).unwrap();
    db.abandon_playlist_scratch().unwrap();
    db.abandon_membership_draft().unwrap();
    assert_eq!(
        db.membership_snapshot_outcome(receipt).unwrap(),
        SnapshotOutcome::Retired(None)
    );
    clean(&db);
    db.validate_playlist_scratch().unwrap();
    db.action_test_connection()
        .pragma_update(None, "user_version", 10)
        .unwrap();
    db.close().unwrap();
    let before = std::fs::read(s.paths.database_path()).unwrap();
    assert!(Database::open(s.paths.clone()).is_err());
    assert_eq!(std::fs::read(s.paths.database_path()).unwrap(), before);
}
#[test]
fn new_order_queries_are_indexed_without_temporary_sort() {
    let (_s, db, _st) = fixture("playlist-plans", 0);
    for sql in [
        "SELECT track_id,ordinal,random_key FROM playlist_order INDEXED BY playlist_random_order WHERE set_id=1 AND (random_key,ordinal)>(x'',-1) ORDER BY random_key,ordinal LIMIT 128",
        "SELECT ordinal,generation FROM playlist_rows WHERE set_id=1 AND ordinal>-1 ORDER BY ordinal LIMIT 1",
        "SELECT track_id,ordinal FROM collection_members WHERE generation=1 AND ordinal>-1 ORDER BY ordinal LIMIT 128",
        "SELECT 1 FROM playlist_rows WHERE generation=1",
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
                .any(|p| p.contains("TEMP B-TREE") || p.contains("SCAN")),
            "{plan:?}"
        );
    }
}

fn wait(mut f: impl FnMut() -> bool) {
    let start = std::time::Instant::now();
    while !f() {
        assert!(start.elapsed() < std::time::Duration::from_secs(15));
        std::thread::yield_now();
    }
}
fn worker_call(worker: &LibraryWorker, r: CRequest) -> Reply {
    worker
        .try_collection(91, r, Cancellation::default())
        .unwrap();
    let mut reply = None;
    wait(|| {
        reply = worker.poll_collection();
        reply.is_some()
    });
    reply.unwrap()
}
#[test]
fn worker_reserved_playback_proof_between_playlist_capture_union_shuffle_feed_delete_cleanup() {
    use crate::{
        query::{Direction, Query},
        worker::playback_authority,
    };
    let (s, db, st) = fixture("playlist-worker-fairness", 270);
    let p = playlist(&db, &(1..=270).collect::<Vec<_>>());
    db.close().unwrap();
    drop(st);
    let worker = LibraryWorker::start(s.paths.clone()).unwrap();
    let path = s.paths.root().join("generated.wav");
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
    let catalog = match worker_call(&worker, CRequest::State).result().unwrap() {
        CResponse::State(s) => s.catalog_revision,
        _ => panic!(),
    };
    let mut serviced = 0;
    let mut proof_step = |request: CRequest| {
        let gate = &worker.control.collections.step_gate;
        let hold = gate.arm();
        worker
            .try_collection(92, request, Cancellation::default())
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
        assert!(reply.result().is_ok(), "{:?}", reply.result());
        serviced += 1;
        reply
    };
    let scope = match proof_step(CRequest::PlaylistsSelection(Request::OpenScope {
        catalog_revision: catalog,
        query_epoch: 1,
        display_epoch: 2,
        descending: false,
    }))
    .result()
    .unwrap()
    {
        CResponse::PlaylistsSelection(Response::Scope(t)) => *t,
        _ => panic!(),
    };
    proof_step(CRequest::PlaylistsSelection(Request::Click {
        token: scope,
        playlist: pid(p),
        checked: true,
    }));
    let cap = match proof_step(CRequest::PlaylistsSelection(Request::OpenCapture {
        token: scope,
        kind: CaptureKind::Checked,
    }))
    .result()
    .unwrap()
    {
        CResponse::PlaylistsSelection(Response::Capture(t)) => *t,
        _ => panic!(),
    };
    proof_step(CRequest::PlaylistsSelection(Request::BuildCapture(cap)));
    let token = match proof_step(CRequest::Action(actions::Request::AdmitPlaylists {
        capture: cap,
        destination: actions::Destination::CreateQueue(name("Fair")),
        order: PlaylistOrder::Shuffle { seed: 99 },
    }))
    .result()
    .unwrap()
    {
        CResponse::Action(actions::Response::Admitted(t)) => *t,
        _ => panic!(),
    };
    loop {
        if matches!(
            proof_step(CRequest::Action(actions::Request::Continue(token)))
                .result()
                .unwrap(),
            CResponse::Action(actions::Response::Progress {
                phase: actions::Phase::Prepared,
                ..
            })
        ) {
            break;
        }
    }
    proof_step(CRequest::Action(actions::Request::Prepared(token)));
    proof_step(CRequest::Action(actions::Request::Publish(token)));
    proof_step(CRequest::Action(actions::Request::Outcome(token)));
    proof_step(CRequest::Action(actions::Request::Retire(token)));
    proof_step(CRequest::PlaylistsSelection(Request::RetireScope(scope)));
    proof_step(CRequest::PlaylistsSelection(Request::Reclaim));
    // Refresh catalog because publication advanced it. Then exercise deletion.
    let catalog = match proof_step(CRequest::State).result().unwrap() {
        CResponse::State(s) => s.catalog_revision,
        _ => panic!(),
    };
    let scope = match proof_step(CRequest::PlaylistsSelection(Request::OpenScope {
        catalog_revision: catalog,
        query_epoch: 3,
        display_epoch: 4,
        descending: false,
    }))
    .result()
    .unwrap()
    {
        CResponse::PlaylistsSelection(Response::Scope(t)) => *t,
        _ => panic!(),
    };
    let cap = match proof_step(CRequest::PlaylistsSelection(Request::OpenCapture {
        token: scope,
        kind: CaptureKind::SingleRow(pid(p)),
    }))
    .result()
    .unwrap()
    {
        CResponse::PlaylistsSelection(Response::Capture(t)) => *t,
        _ => panic!(),
    };
    let delete = match proof_step(CRequest::PlaylistsSelection(Request::BeginDelete(cap)))
        .result()
        .unwrap()
    {
        CResponse::PlaylistsSelection(Response::Deleting(t)) => *t,
        _ => panic!(),
    };
    proof_step(CRequest::PlaylistsSelection(Request::ContinueDelete(
        delete,
    )));
    proof_step(CRequest::PlaylistsSelection(Request::DeleteOutcome(delete)));
    proof_step(CRequest::PlaylistsSelection(Request::RetireDelete(delete)));
    proof_step(CRequest::Reclaim);
    println!("reserved playlist proof services: {serviced}");
    assert!(serviced >= 30);
    worker.shutdown().unwrap();
}
#[test]
fn worker_precancel_preserves_playlist_capture_and_delete_commit_wins() {
    let (s, db, st) = fixture("playlist-worker-cancel", 1);
    let p = playlist(&db, &[1]);
    let catalog = db.collection_state().unwrap().catalog_revision;
    db.close().unwrap();
    drop(st);
    let worker = LibraryWorker::start(s.paths.clone()).unwrap();
    let scope = match worker_call(
        &worker,
        CRequest::PlaylistsSelection(Request::OpenScope {
            catalog_revision: catalog,
            query_epoch: 1,
            display_epoch: 2,
            descending: false,
        }),
    )
    .result()
    .unwrap()
    {
        CResponse::PlaylistsSelection(Response::Scope(t)) => *t,
        _ => panic!(),
    };
    let cap = match worker_call(
        &worker,
        CRequest::PlaylistsSelection(Request::OpenCapture {
            token: scope,
            kind: CaptureKind::SingleRow(pid(p)),
        }),
    )
    .result()
    .unwrap()
    {
        CResponse::PlaylistsSelection(Response::Capture(t)) => *t,
        _ => panic!(),
    };
    let cancelled = Cancellation::default();
    cancelled.cancel();
    worker
        .try_collection(
            93,
            CRequest::PlaylistsSelection(Request::BeginDelete(cap)),
            cancelled.clone(),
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
        CRequest::PlaylistsSelection(Request::BeginDelete(cap)),
    )
    .result()
    .unwrap()
    {
        CResponse::PlaylistsSelection(Response::Deleting(t)) => *t,
        _ => panic!(),
    };
    let gate = &worker.control.collections.step_gate;
    let hold = gate.arm();
    let cancel = Cancellation::default();
    worker
        .try_collection(
            94,
            CRequest::PlaylistsSelection(Request::ContinueDelete(token)),
            cancel.clone(),
        )
        .unwrap();
    wait(|| gate.reached.load(Ordering::Acquire));
    cancel.cancel();
    drop(hold);
    let mut reply = None;
    wait(|| {
        reply = worker.poll_collection();
        reply.is_some()
    });
    assert!(matches!(
        reply.unwrap().result().unwrap(),
        CResponse::PlaylistsSelection(Response::Deleted(DeleteOutcome {
            deleted: 1,
            complete: true,
            ..
        }))
    ));
    worker
        .try_collection(
            95,
            CRequest::PlaylistsSelection(Request::CancelDelete(token)),
            cancelled.clone(),
        )
        .unwrap();
    let mut reply = None;
    wait(|| {
        reply = worker.poll_collection();
        reply.is_some()
    });
    assert!(matches!(
        reply.unwrap().result().unwrap(),
        CResponse::PlaylistsSelection(Response::Deleted(DeleteOutcome {
            deleted: 1,
            cancelled: false,
            ..
        }))
    ));
    worker
        .try_collection(
            96,
            CRequest::PlaylistsSelection(Request::RetireDelete(token)),
            cancelled,
        )
        .unwrap();
    let mut reply = None;
    wait(|| {
        reply = worker.poll_collection();
        reply.is_some()
    });
    assert!(reply.unwrap().result().is_ok());
    worker.shutdown().unwrap();
}

#[test]
fn cancellation_at_new_phases_preserves_old_head_and_reclaims_references() {
    let (_s, db, mut st) = fixture("playlist-cancel-phases", 270);
    let p = playlist(&db, &(1..=270).collect::<Vec<_>>());
    let q = db.create_user_queue(name("Old")).unwrap();
    let q = db.append_member(q, track(270)).unwrap();
    for stop in [
        actions::Phase::Union,
        actions::Phase::Shuffle,
        actions::Phase::OrderedCapture,
        actions::Phase::Seal,
        actions::Phase::Prepared,
    ] {
        let scope = open(&mut st, &db, false);
        let cap = checked(&mut st, &db, scope, &[p]);
        let token = admit(
            &mut st,
            &db,
            cap,
            actions::Destination::Append(q),
            PlaylistOrder::Shuffle { seed: 10 },
        );
        loop {
            if matches!(st.action_step(&db,OWNER,actions::Request::Continue(token)).unwrap(),actions::Response::Progress {phase,..} if phase==stop)
            {
                break;
            }
        }
        assert_eq!(members(&db, q), [270]);
        retire(&mut st, &db, token);
        call(&mut st, &db, Request::RetireScope(scope));
        clean(&db);
        for _ in 0..5 {
            db.cleanup_collection_chunk().unwrap();
        }
        assert_eq!(
            db.membership_snapshot_outcome(token.receipt()).unwrap(),
            SnapshotOutcome::NotRetained
        );
    }
}
#[test]
fn public_recovered_delete_readback_and_retirement_do_not_resume_mutation() {
    let (s, db, mut st) = fixture("playlist-public-recovery", 1);
    let a = playlist(&db, &[1]);
    let b = playlist(&db, &[1]);
    let scope = open(&mut st, &db, false);
    let cap = checked(&mut st, &db, scope, &[a, b]);
    let token = deletion(&mut st, &db, cap);
    call(&mut st, &db, Request::ContinueDelete(token));
    let value = token.receipt().get();
    drop(st);
    db.close().unwrap();
    let worker = LibraryWorker::start(s.paths.clone()).unwrap();
    let receipt = DeleteReceipt::new(value).unwrap();
    assert!(matches!(
        worker_call(
            &worker,
            CRequest::PlaylistsSelection(Request::RecoverDelete(receipt))
        )
        .result()
        .unwrap(),
        CResponse::PlaylistsSelection(Response::Recovered(Some(DeleteOutcome {
            deleted: 1,
            total: 2,
            complete: true,
            cancelled: true,
            ..
        })))
    ));
    assert!(matches!(
        worker_call(
            &worker,
            CRequest::PlaylistsSelection(Request::RetireRecoveredDelete(receipt))
        )
        .result()
        .unwrap(),
        CResponse::PlaylistsSelection(Response::Recovered(Some(DeleteOutcome { deleted: 1, .. })))
    ));
    for _ in 0..4 {
        worker_call(&worker, CRequest::PlaylistsSelection(Request::Reclaim))
            .result()
            .unwrap();
    }
    assert!(matches!(
        worker_call(
            &worker,
            CRequest::PlaylistsSelection(Request::RecoverDelete(receipt))
        )
        .result()
        .unwrap(),
        CResponse::PlaylistsSelection(Response::Recovered(None))
    ));
    assert!(
        worker_call(&worker, CRequest::Summary(b.id))
            .result()
            .is_ok()
    );
    worker.shutdown().unwrap();
}

#[test]
fn source_mutation_during_multibatch_capture_rejects_without_transfer() {
    let (_s, db, mut st) = fixture("playlist-capture-mutation", 0);
    let mut ps = Vec::new();
    for _ in 0..129 {
        ps.push(playlist(&db, &[]));
    }
    let scope = open(&mut st, &db, false);
    for p in &ps {
        call(
            &mut st,
            &db,
            Request::Click {
                token: scope,
                playlist: pid(*p),
                checked: true,
            },
        );
    }
    let cap = capture(&mut st, &db, scope, CaptureKind::Checked);
    assert!(matches!(
        call(&mut st, &db, Request::BuildCapture(cap)),
        Response::Progress {
            inspected: 128,
            complete: false,
            count: 128
        }
    ));
    db.rename_collection(ps[128], name("Changed mid-capture"))
        .unwrap();
    assert!(
        st.playlists
            .step(&db, OWNER, Request::BuildCapture(cap))
            .is_err()
    );
    assert_eq!(st.playlists.capture, Some(cap));
    call(&mut st, &db, Request::RetireScope(scope));
    clean(&db);
}
#[test]
fn descending_catalog_capture_includes_maximum_playlist_id() {
    let (_s, db, mut st) = fixture("playlist-max-id", 0);
    let _ = playlist(&db, &[]);
    db.action_test_connection()
        .execute(
            "UPDATE sqlite_sequence SET seq=9223372036854775806 WHERE name='collections'",
            [],
        )
        .unwrap();
    let p = playlist(&db, &[]);
    assert_eq!(pid(p).get(), i64::MAX);
    let scope = open(&mut st, &db, true);
    let cap = checked(&mut st, &db, scope, &[p]);
    let count: u64 = db
        .action_test_connection()
        .query_row(
            "SELECT row_count FROM playlist_sets WHERE id=?1",
            [cap.id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(count, 1);
    call(&mut st, &db, Request::RetireScope(scope));
    clean(&db);
}
#[test]
fn corrupted_playlist_scratch_counters_and_lifetime_references_are_refused_preserved() {
    for sql in [
        "UPDATE playlist_sets SET row_count=row_count+1 WHERE kind=1",
        "UPDATE playlist_rows SET generation=999999 WHERE generation IS NOT NULL",
        "UPDATE playlist_rows SET generation=NULL WHERE generation IS NOT NULL",
        "UPDATE playlist_rows SET captured_name=NULL WHERE generation IS NOT NULL",
    ] {
        let (s, db, mut st) = fixture("playlist-scratch-invalid", 1);
        let p = playlist(&db, &[1]);
        let scope = open(&mut st, &db, false);
        let _ = checked(&mut st, &db, scope, &[p]);
        db.action_test_connection().execute(sql, []).unwrap();
        drop(st);
        db.close().unwrap();
        let before = std::fs::read(s.paths.database_path()).unwrap();
        assert!(Database::open(s.paths.clone()).is_err(), "{sql}");
        assert_eq!(std::fs::read(s.paths.database_path()).unwrap(), before);
    }
}

#[test]
fn deletion_retirement_lost_reply_keeps_readback_and_live_owner_cleanup_guard() {
    let (_s, db, mut st) = fixture("playlist-retire-uncertain", 1);
    let p = playlist(&db, &[1]);
    let scope = open(&mut st, &db, false);
    let cap = checked(&mut st, &db, scope, &[p]);
    let token = deletion(&mut st, &db, cap);
    call(&mut st, &db, Request::ContinueDelete(token));
    // Simulate the retirement marker committing but its return being lost.
    db.playlist_retire(token.receipt().get()).unwrap();
    assert!(matches!(
        call(&mut st, &db, Request::Reclaim),
        Response::Reclaimed { removed: 0, .. }
    ));
    assert_eq!(outcome(&mut st, &db, token).deleted, 1);
    assert!(matches!(
        call(&mut st, &db, Request::RetireDelete(token)),
        Response::Deleted(DeleteOutcome {
            deleted: 1,
            complete: true,
            ..
        })
    ));
    call(&mut st, &db, Request::Reclaim);
    assert!(
        db.playlist_delete_outcome(token.receipt())
            .unwrap()
            .is_none()
    );
}
#[test]
fn deletion_retire_failure_retains_owner_until_explicit_success() {
    let (_s, db, mut st) = fixture("playlist-retire-failure", 1);
    let p = playlist(&db, &[1]);
    let scope = open(&mut st, &db, false);
    let cap = checked(&mut st, &db, scope, &[p]);
    let token = deletion(&mut st, &db, cap);
    call(&mut st, &db, Request::ContinueDelete(token));
    db.action_test_connection().execute_batch("CREATE TEMP TRIGGER retirement_failure BEFORE UPDATE OF state ON playlist_sets WHEN new.state=5 BEGIN SELECT RAISE(ABORT,'generated retirement failure'); END").unwrap();
    assert!(
        st.playlists
            .step(&db, OWNER, Request::RetireDelete(token))
            .is_err()
    );
    assert!(st.playlists.deletion.is_some());
    assert_eq!(outcome(&mut st, &db, token).deleted, 1);
    db.action_test_connection()
        .execute_batch("DROP TRIGGER temp.retirement_failure")
        .unwrap();
    call(&mut st, &db, Request::RetireDelete(token));
    assert!(st.playlists.deletion.is_none());
}

// F1 repair: admission must reject persisted progress that could manufacture a
// recovery result before the worker's abandonment marker is allowed to write.
#[test]
fn deletion_admission_corrupt_progress_refused_preserved_before_abandonment() {
    for case in 0..14 {
        let (s, db, mut st) = fixture("deletion-admission-corrupt", 0);
        let ps = (0..3).map(|_| playlist(&db, &[])).collect::<Vec<_>>();
        let scope = open(&mut st, &db, false);
        let cap = checked(&mut st, &db, scope, &ps);
        let token = deletion(&mut st, &db, cap);
        let sql = match case {
            0 => "UPDATE playlist_sets SET deleted=1 WHERE state=3",
            1 => "UPDATE playlist_sets SET skipped=1 WHERE state=3",
            2 => "UPDATE playlist_sets SET delete_total=delete_total+1 WHERE state=3",
            3 => "UPDATE playlist_sets SET state=4 WHERE state=3",
            4 => "UPDATE playlist_sets SET cancelled=1 WHERE state=3",
            5 => "UPDATE playlist_sets SET state=1 WHERE state=3",
            6 => "UPDATE playlist_sets SET delete_total=NULL WHERE state=3",
            7 => {
                call(&mut st, &db, Request::ContinueDelete(token));
                "UPDATE playlist_sets SET deleted=0 WHERE state=3"
            }
            8 => {
                call(&mut st, &db, Request::ContinueDelete(token));
                call(&mut st, &db, Request::CancelDelete(token));
                "UPDATE playlist_sets SET cancelled=0 WHERE state=4"
            }
            9 => {
                for _ in 0..3 {
                    call(&mut st, &db, Request::ContinueDelete(token));
                }
                "UPDATE playlist_sets SET state=3 WHERE state=4"
            }
            10 => {
                for _ in 0..3 {
                    call(&mut st, &db, Request::ContinueDelete(token));
                }
                "UPDATE playlist_sets SET cancelled=1 WHERE state=4"
            }
            11 => {
                call(&mut st, &db, Request::ContinueDelete(token));
                call(&mut st, &db, Request::RetireDelete(token));
                "UPDATE playlist_sets SET deleted=0 WHERE delete_total IS NOT NULL"
            }
            12 => {
                call(&mut st, &db, Request::ContinueDelete(token));
                call(&mut st, &db, Request::CancelDelete(token));
                "UPDATE playlist_sets SET delete_total=delete_total+1 WHERE state=4"
            }
            _ => "UPDATE playlist_sets SET delete_total=0 WHERE state=3",
        };
        db.action_test_connection().execute(sql, []).unwrap();
        drop(st);
        db.close().unwrap();
        let before = std::fs::read(s.paths.database_path()).unwrap();
        let failed = LibraryWorker::start(s.paths.clone())
            .err()
            .expect("corrupt deletion input must be refused");
        assert!(
            matches!(failed, LibraryError::InvalidSchema),
            "case {case}: {failed:?}"
        );
        assert_eq!(
            std::fs::read(s.paths.database_path()).unwrap(),
            before,
            "case {case}: no abandonment/repair write"
        );
        println!("corrupt progress case {case}: refused/preserved");
    }
}

#[test]
fn deletion_admission_nondeletion_state_fields_refused_preserved() {
    for sql in [
        "UPDATE playlist_sets SET cancelled=1 WHERE kind=1",
        "UPDATE playlist_sets SET delete_total=row_count WHERE kind=1",
        "UPDATE playlist_sets SET state=3 WHERE kind=1",
        "UPDATE playlist_sets SET state=4 WHERE kind=1",
    ] {
        let (s, db, mut st) = fixture("deletion-admission-fields", 0);
        let p = playlist(&db, &[]);
        let scope = open(&mut st, &db, false);
        let _cap = checked(&mut st, &db, scope, &[p]);
        db.action_test_connection().execute(sql, []).unwrap();
        drop(st);
        db.close().unwrap();
        let before = std::fs::read(s.paths.database_path()).unwrap();
        assert!(
            matches!(
                LibraryWorker::start(s.paths.clone()),
                Err(LibraryError::InvalidSchema)
            ),
            "{sql}"
        );
        assert_eq!(std::fs::read(s.paths.database_path()).unwrap(), before);
    }
}

#[test]
fn deletion_admission_retired_surviving_reference_corruption_refused_preserved() {
    let (s, db, mut st) = fixture("deletion-admission-retired-invalid", 0);
    let ps = (0..140).map(|_| playlist(&db, &[])).collect::<Vec<_>>();
    let scope = open(&mut st, &db, false);
    let cap = checked(&mut st, &db, scope, &ps);
    let token = deletion(&mut st, &db, cap);
    call(&mut st, &db, Request::ContinueDelete(token));
    call(&mut st, &db, Request::RetireDelete(token));
    assert_eq!(db.cleanup_playlist_chunk(None).unwrap().0, 128);
    db.action_test_connection()
        .execute(
            "UPDATE playlist_rows SET generation=NULL WHERE set_id=?1 AND ordinal=139",
            [token.receipt().get()],
        )
        .unwrap();
    drop(st);
    db.close().unwrap();
    let before = std::fs::read(s.paths.database_path()).unwrap();
    assert!(matches!(
        LibraryWorker::start(s.paths.clone()),
        Err(LibraryError::InvalidSchema)
    ));
    assert_eq!(std::fs::read(s.paths.database_path()).unwrap(), before);
}

#[test]
fn deletion_admission_persisted_partial_cancelled_complete_and_reclaimed_roundtrip() {
    for mode in 0..8 {
        let (s, db, mut st) = fixture("deletion-admission-roundtrip", 0);
        let count = if mode == 3 {
            140
        } else if matches!(mode, 4 | 5 | 7) {
            0
        } else {
            3
        };
        let ps = (0..count).map(|_| playlist(&db, &[])).collect::<Vec<_>>();
        let scope = open(&mut st, &db, false);
        let cap = checked(&mut st, &db, scope, &ps);
        let token = deletion(&mut st, &db, cap);
        let (deleted, skipped, cancelled) = match mode {
            1..=3 => {
                call(&mut st, &db, Request::ContinueDelete(token));
                db.rename_collection(ps[1], name("Changed captured playlist"))
                    .unwrap();
                call(&mut st, &db, Request::ContinueDelete(token));
                if mode == 2 {
                    call(&mut st, &db, Request::CancelDelete(token));
                }
                if mode == 3 {
                    call(&mut st, &db, Request::RetireDelete(token));
                    assert_eq!(db.cleanup_playlist_chunk(None).unwrap().0, 128);
                    let remaining: u64 = db
                        .action_test_connection()
                        .query_row(
                            "SELECT row_count FROM playlist_sets WHERE id=?1",
                            [token.receipt().get()],
                            |r| r.get(0),
                        )
                        .unwrap();
                    assert_eq!(remaining, 12); // Original total140/counters survive cleanup.
                }
                (1, 1, true)
            }
            5 => {
                call(&mut st, &db, Request::ContinueDelete(token));
                (0, 0, false)
            }
            6 => {
                for _ in 0..3 {
                    call(&mut st, &db, Request::ContinueDelete(token));
                }
                (3, 0, false)
            }
            7 => {
                call(&mut st, &db, Request::CancelDelete(token));
                (0, 0, true)
            }
            _ => (0, 0, true),
        };
        let receipt_file = s.paths.data_dir().join("deletion-receipt.txt");
        std::fs::write(&receipt_file, token.receipt().get().to_string()).unwrap();
        drop(st);
        db.close().unwrap();
        let receipt = DeleteReceipt::new(
            std::fs::read_to_string(receipt_file)
                .unwrap()
                .parse()
                .unwrap(),
        )
        .unwrap();
        let worker = LibraryWorker::start(s.paths.clone()).unwrap();
        let recovered = match worker_call(
            &worker,
            CRequest::PlaylistsSelection(Request::RecoverDelete(receipt)),
        )
        .result()
        .unwrap()
        {
            CResponse::PlaylistsSelection(Response::Recovered(Some(outcome))) => *outcome,
            _ => panic!(),
        };
        assert_eq!(
            (
                recovered.total,
                recovered.deleted,
                recovered.skipped,
                recovered.complete,
                recovered.cancelled
            ),
            (count, deleted, skipped, true, cancelled),
            "mode {mode}"
        );
        assert!(
            matches!(worker_call(&worker, CRequest::PlaylistCount).result().unwrap(), CResponse::Number(n) if *n == count-deleted)
        );
        assert!(
            matches!(worker_call(&worker, CRequest::PlaylistsSelection(Request::RetireRecoveredDelete(receipt))).result().unwrap(), CResponse::PlaylistsSelection(Response::Recovered(Some(outcome))) if *outcome == recovered)
        );
        for _ in 0..5 {
            worker_call(&worker, CRequest::PlaylistsSelection(Request::Reclaim))
                .result()
                .unwrap();
        }
        assert!(matches!(
            worker_call(
                &worker,
                CRequest::PlaylistsSelection(Request::RecoverDelete(receipt))
            )
            .result()
            .unwrap(),
            CResponse::PlaylistsSelection(Response::Recovered(None))
        ));
        worker.shutdown().unwrap();
        println!("persisted roundtrip mode {mode}: exact counters retained, then reclaimed");
    }
}

fn all(st: &mut super::super::State, db: &Database, r: Request) -> AllProgress {
    let Response::All { progress, .. } = call(st, db, r) else {
        panic!()
    };
    progress
}
#[test]
fn playlist_all_sparse_catalog_offscreen_clear_capture_and_steps() {
    let (_s, db, mut st) = fixture("playlist-all-catalog", 1);
    let mut ids = Vec::new();
    for _ in 0..270 {
        ids.push(pid(playlist(&db, &[])));
    }
    let token = open(&mut st, &db, false);
    // Capture starts over a truly sparse scope and must stay empty while all
    // subsequently inserts physical checkbox values beyond the first viewport.
    let cap = capture(&mut st, &db, token, CaptureKind::Checked);
    let p = all(
        &mut st,
        &db,
        Request::BeginAll {
            token,
            operation: 1,
            checked: true,
        },
    );
    assert_eq!(p.total, Some(270));
    let first = all(
        &mut st,
        &db,
        Request::ContinueAll {
            token,
            operation: 1,
            step: 1,
        },
    );
    assert!(first.inspected <= 128);
    assert!(first.checked_count > 0);
    assert_eq!(
        all(
            &mut st,
            &db,
            Request::ContinueAll {
                token,
                operation: 1,
                step: 1
            }
        ),
        first
    );
    let mut step = 2;
    loop {
        let p = all(
            &mut st,
            &db,
            Request::ContinueAll {
                token,
                operation: 1,
                step,
            },
        );
        assert!(p.inspected <= 128);
        if !p.phase.pending() {
            assert_eq!(p.checked_count, 270);
            break;
        }
        step += 1;
    }
    for i in [0, 135, 269] {
        assert!(matches!(
            call(
                &mut st,
                &db,
                Request::InspectPoint {
                    token,
                    playlist: ids[i]
                }
            ),
            Response::Point(true)
        ));
    }
    build(&mut st, &db, cap);
    assert_eq!(db.playlist_build_capture(token.id, cap.id).unwrap().2, 0);
    call(&mut st, &db, Request::RetireCapture(cap));
    all(
        &mut st,
        &db,
        Request::RetireAll {
            token,
            operation: 1,
        },
    );
    all(
        &mut st,
        &db,
        Request::BeginAll {
            token,
            operation: 2,
            checked: false,
        },
    );
    let first = all(
        &mut st,
        &db,
        Request::ContinueAll {
            token,
            operation: 2,
            step: 1,
        },
    );
    let p = all(
        &mut st,
        &db,
        Request::CancelAll {
            token,
            operation: 2,
            step: 2,
        },
    );
    assert_eq!(p.phase, AllPhase::Cancelled);
    assert_eq!(p.checked_count, first.checked_count);
    assert!(p.checked_count > 0 && p.checked_count < 270);
    all(
        &mut st,
        &db,
        Request::BeginAll {
            token,
            operation: 3,
            checked: false,
        },
    );
    let mut step = 1;
    loop {
        let p = all(
            &mut st,
            &db,
            Request::ContinueAll {
                token,
                operation: 3,
                step,
            },
        );
        if !p.phase.pending() {
            assert_eq!(p.checked_count, 0);
            break;
        }
        step += 1;
    }
    db.validate_playlist_scratch().unwrap();
}
